//! View-scoped background and async tasks: started when a view appears, cancelled automatically
//! when it disappears, and cancelled and restarted whenever a tracked key changes.

use crate::environment::EnvironmentValues;
use crate::environment::prop::Prop;
use crate::tree::ElementId;
use crate::view::update::UpdateOutcome;
use crate::view::{LowerContext, View, ViewNode};
use elg_core::ui_tasks::{deliver_foreign_exception, post_ui_task};
use elg_reactive::{
    Scope, ScopeRef, State, current_scope_ref, effect, on_scope_end, queue_lifecycle_action,
    untrack,
};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll, Wake, Waker};

/// A thread-safe cancellation token shared with background work started by a view task.
#[derive(Clone, Default)]
pub struct TaskToken {
    cancelled: Arc<AtomicBool>,
}

impl TaskToken {
    /// Whether the task has been cancelled (manually, by a key change, or because the view
    /// disappeared).
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// Marks the token cancelled. Cooperative background code checks [`Self::is_cancelled`] to
    /// stop early.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

/// A UI-thread handle to one execution of a view task, allowing manual cancellation or inspection.
#[derive(Clone)]
pub struct TaskHandle {
    run: Rc<TaskRun>,
}

impl TaskHandle {
    /// Cancels this task execution immediately: marks its token cancelled, runs registered
    /// `on_cancel` hooks, drops pending completions and local futures, and ends its reactive
    /// scope.
    pub fn cancel(&self) {
        self.run.cancel();
    }

    /// Whether this task execution has been cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.run.is_cancelled()
    }

    /// Returns a `Send + Sync` cancellation token for passing into background closures.
    pub fn token(&self) -> TaskToken {
        self.run.token.clone()
    }
}

/// Context handed to a `.task` or `.task_id` closure when the task starts on the UI thread.
#[derive(Clone)]
pub struct TaskContext {
    run: Rc<TaskRun>,
}

impl TaskContext {
    /// A `Send + Sync` cancellation token for passing to background work.
    pub fn token(&self) -> TaskToken {
        self.run.token.clone()
    }

    /// A UI-thread handle that can cancel this task execution from callbacks or child views.
    pub fn handle(&self) -> TaskHandle {
        TaskHandle {
            run: self.run.clone(),
        }
    }

    /// Whether this task execution has already been cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.run.is_cancelled()
    }

    /// Cancels this task execution immediately.
    pub fn cancel(&self) {
        self.run.cancel();
    }

    /// Registers a UI-thread cleanup callback that runs when this task is cancelled (on disappear,
    /// key change, or [`Self::cancel`]). Runs immediately if already cancelled.
    pub fn on_cancel(&self, cleanup: impl FnOnce() + 'static) {
        if self.is_cancelled() {
            cleanup();

            return;
        }

        self.run.cleanups.borrow_mut().push(Box::new(cleanup));
    }

    /// Runs `work` off the UI thread (on a shared worker pool on desktop, or asynchronously via the
    /// UI task queue on platforms without threads such as WebAssembly) and delivers its result to
    /// `then` on the UI thread if this task has not been cancelled.
    ///
    /// `then` stays on the UI thread and may capture `State`, `Binding`, or other thread-local
    /// handles. If the task is cancelled before `then` runs, `then` is dropped without being
    /// called.
    pub fn spawn<R: Send + 'static>(
        &self,
        work: impl FnOnce(TaskToken) -> R + Send + 'static,
        then: impl FnOnce(R) + 'static,
    ) {
        if self.is_cancelled() {
            return;
        }

        let completion_id = next_id();
        let token = self.token();
        let run = self.run.clone();

        PENDING_COMPLETIONS.with(|map| {
            map.borrow_mut().insert(
                completion_id,
                Box::new(move |boxed: Box<dyn Any + Send>| {
                    if let Ok(value) = boxed.downcast::<R>() {
                        then(*value);
                    }
                }),
            );
        });
        run.completions.borrow_mut().push(completion_id);

        let worker_token = token.clone();
        let finish_token = token;

        run_background(move || {
            if worker_token.is_cancelled() {
                return;
            }

            let outcome = catch_unwind(AssertUnwindSafe(move || work(worker_token)));

            match outcome {
                Ok(result) => {
                    if finish_token.is_cancelled() {
                        return;
                    }

                    post_ui_task(move || {
                        let callback =
                            PENDING_COMPLETIONS.with(|map| map.borrow_mut().remove(&completion_id));

                        if !finish_token.is_cancelled()
                            && let Some(callback) = callback
                        {
                            callback(Box::new(result));
                        }
                    });
                }
                Err(payload) => {
                    post_ui_task(move || {
                        let _ =
                            PENDING_COMPLETIONS.with(|map| map.borrow_mut().remove(&completion_id));
                    });
                    deliver_foreign_exception(payload);
                }
            }
        });
    }

    /// Spawns a `!Send` future on the UI thread driven through Elegance's UI task queue.
    ///
    /// The future is dropped immediately if the task is cancelled, stopping further polling and
    /// releasing any captured resources. Works identically on desktop and WebAssembly.
    pub fn spawn_future(&self, future: impl Future<Output = ()> + 'static) {
        if self.is_cancelled() {
            return;
        }

        let future_id = next_id();
        let waker = Arc::new(LocalWaker {
            id: future_id,
            scheduled: AtomicBool::new(false),
        });
        let entry = LocalFuture {
            future: Box::pin(future),
            token: self.token(),
            waker,
        };

        LOCAL_FUTURES.with(|map| {
            map.borrow_mut().insert(future_id, entry);
        });
        self.run.futures.borrow_mut().push(future_id);

        poll_local_future(future_id);
    }

    /// Starts `work` on the background worker pool (or UI task queue on WebAssembly) and returns a
    /// future that resolves with its output on the UI thread.
    pub fn background<R: Send + 'static>(
        &self,
        work: impl FnOnce(TaskToken) -> R + Send + 'static,
    ) -> BackgroundFuture<R> {
        let state = Arc::new(Mutex::new(BackgroundState {
            result: None,
            waker: None,
        }));

        if self.is_cancelled() {
            return BackgroundFuture { state };
        }

        let token = self.token();
        let worker_token = token.clone();
        let shared = state.clone();

        run_background(move || {
            if worker_token.is_cancelled() {
                return;
            }

            match catch_unwind(AssertUnwindSafe(move || work(worker_token))) {
                Ok(result) => {
                    if token.is_cancelled() {
                        return;
                    }

                    let waker = match shared.lock() {
                        Ok(mut guard) => {
                            guard.result = Some(result);
                            guard.waker.take()
                        }
                        Err(_) => None,
                    };

                    if let Some(waker) = waker {
                        waker.wake();
                    }
                }
                Err(payload) => deliver_foreign_exception(payload),
            }
        });

        BackgroundFuture { state }
    }
}

struct BackgroundState<R> {
    result: Option<R>,
    waker: Option<Waker>,
}

/// Future returned by [`TaskContext::background`], resolving on the UI thread when background work
/// completes.
pub struct BackgroundFuture<R> {
    state: Arc<Mutex<BackgroundState<R>>>,
}

impl<R> Future for BackgroundFuture<R> {
    type Output = R;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let Ok(mut guard) = self.state.lock() else {
            return Poll::Pending;
        };

        if let Some(result) = guard.result.take() {
            return Poll::Ready(result);
        }

        guard.waker = Some(cx.waker().clone());

        Poll::Pending
    }
}

type Completion = Box<dyn FnOnce(Box<dyn Any + Send>)>;

struct LocalWaker {
    id: u64,
    scheduled: AtomicBool,
}

impl Wake for LocalWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if !self.scheduled.swap(true, Ordering::AcqRel) {
            let id = self.id;

            post_ui_task(move || poll_local_future(id));
        }
    }
}

struct LocalFuture {
    future: Pin<Box<dyn Future<Output = ()>>>,
    token: TaskToken,
    waker: Arc<LocalWaker>,
}

thread_local! {
    static PENDING_COMPLETIONS: RefCell<HashMap<u64, Completion>> = RefCell::new(HashMap::new());
    static LOCAL_FUTURES: RefCell<HashMap<u64, LocalFuture>> = RefCell::new(HashMap::new());
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

fn poll_local_future(id: u64) {
    // Take ownership out of the map before polling so reentrant spawns or cancellations inside
    // `poll` never conflict with an active borrow.
    let Some(mut entry) = LOCAL_FUTURES.with(|map| map.borrow_mut().remove(&id)) else {
        return;
    };

    entry.waker.scheduled.store(false, Ordering::Release);

    if entry.token.is_cancelled() {
        return;
    }

    let waker = Waker::from(entry.waker.clone());
    let mut cx = Context::from_waker(&waker);

    if entry.future.as_mut().poll(&mut cx).is_pending() && !entry.token.is_cancelled() {
        LOCAL_FUTURES.with(|map| {
            map.borrow_mut().insert(id, entry);
        });
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// Shared background worker pool for desktop platforms. Returns `None` where threads cannot be
/// spawned (such as `wasm32-unknown-unknown`), falling back to asynchronous execution on the UI
/// task queue.
fn worker_threads() -> &'static Option<Mutex<Sender<Job>>> {
    static QUEUE: OnceLock<Option<Mutex<Sender<Job>>>> = OnceLock::new();

    QUEUE.get_or_init(|| {
        let (sender, receiver) = channel::<Job>();
        let receiver = Arc::new(Mutex::new(receiver));
        let mut running = 0;
        let count = (std::thread::available_parallelism().map_or(2, usize::from) / 2).clamp(2, 4);

        for index in 0..count {
            let receiver = receiver.clone();
            let started = std::thread::Builder::new()
                .name(format!("elg-task-{index}"))
                .spawn(move || {
                    while let Some(job) = receiver.lock().ok().and_then(|queue| queue.recv().ok()) {
                        job();
                    }
                });

            running += usize::from(started.is_ok());
        }

        (running > 0).then(|| Mutex::new(sender))
    })
}

fn run_background(job: impl FnOnce() + Send + 'static) {
    let job: Job = Box::new(job);

    match worker_threads() {
        Some(queue) => {
            if let Ok(sender) = queue.lock() {
                let _ = sender.send(job);
            }
        }
        None => post_ui_task(job),
    }
}

/// One active execution of a view task and all resources owned by it.
struct TaskRun {
    token: TaskToken,
    scope: RefCell<Option<Scope>>,
    cleanups: RefCell<Vec<Box<dyn FnOnce()>>>,
    completions: RefCell<Vec<u64>>,
    futures: RefCell<Vec<u64>>,
}

impl TaskRun {
    fn start(work: &Rc<dyn Fn(TaskContext)>) -> Rc<Self> {
        let run = Rc::new(Self {
            token: TaskToken::default(),
            scope: RefCell::new(None),
            cleanups: RefCell::new(Vec::new()),
            completions: RefCell::new(Vec::new()),
            futures: RefCell::new(Vec::new()),
        });
        let scope = Scope::new();
        let context = TaskContext { run: run.clone() };

        scope.run(|| work(context));

        if run.is_cancelled() {
            drop(scope);
        } else {
            *run.scope.borrow_mut() = Some(scope);
        }

        run
    }

    fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    fn cancel(&self) {
        if self.token.cancelled.swap(true, Ordering::AcqRel) {
            return;
        }

        // Drop pending UI completions and local futures outside their table borrows.
        let completion_ids = std::mem::take(&mut *self.completions.borrow_mut());
        let dropped_completions: Vec<Completion> = PENDING_COMPLETIONS.with(|map| {
            let mut map = map.borrow_mut();

            completion_ids
                .into_iter()
                .filter_map(|id| map.remove(&id))
                .collect()
        });
        drop(dropped_completions);

        let future_ids = std::mem::take(&mut *self.futures.borrow_mut());
        let dropped_futures: Vec<LocalFuture> = LOCAL_FUTURES.with(|map| {
            let mut map = map.borrow_mut();

            future_ids
                .into_iter()
                .filter_map(|id| map.remove(&id))
                .collect()
        });
        drop(dropped_futures);

        let cleanups = std::mem::take(&mut *self.cleanups.borrow_mut());

        for cleanup in cleanups {
            cleanup();
        }

        let scope = self.scope.borrow_mut().take();

        drop(scope);
    }
}

/// A view-scoped task started on appear and cancelled on disappear.
pub(crate) struct TaskNode {
    pub(crate) content: View,
    pub(crate) work: Rc<dyn Fn(TaskContext)>,
}

struct TaskSlot {
    appeared: Cell<bool>,
    gone: Cell<bool>,
    work: RefCell<Rc<dyn Fn(TaskContext)>>,
    active: RefCell<Option<Rc<TaskRun>>>,
    parent_scope: Option<ScopeRef>,
}

impl TaskSlot {
    fn start(&self) {
        if self.gone.get() {
            return;
        }

        if let Some(previous) = self.active.borrow_mut().take() {
            previous.cancel();
        }

        let work = self.work.borrow().clone();
        let run = match &self.parent_scope {
            Some(scope) => scope.run(|| TaskRun::start(&work)),
            None => Some(TaskRun::start(&work)),
        };

        if let Some(run) = run {
            if self.gone.get() {
                run.cancel();
            } else {
                *self.active.borrow_mut() = Some(run);
            }
        }
    }

    fn cancel(&self) {
        if let Some(active) = self.active.borrow_mut().take() {
            active.cancel();
        }
    }
}

impl ViewNode for TaskNode {
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = self.content.lower(context);
        let slot = Rc::new(TaskSlot {
            appeared: Cell::new(false),
            gone: Cell::new(false),
            work: RefCell::new(self.work.clone()),
            active: RefCell::new(None),
            parent_scope: current_scope_ref(),
        });

        context.tree().add_component(id, slot.clone());

        let appearing = slot.clone();

        queue_lifecycle_action(move || {
            if appearing.gone.get() {
                return;
            }

            appearing.appeared.set(true);
            appearing.start();
        });

        on_scope_end(move || {
            slot.gone.set(true);
            slot.cancel();
        });

        id
    }

    fn update_outcome(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> UpdateOutcome {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<TaskNode>()) else {
            return UpdateOutcome::Failed;
        };

        let Some(slot) = context
            .tree()
            .component(id, depth)
            .and_then(|entry| entry.downcast::<TaskSlot>().ok())
        else {
            return UpdateOutcome::Failed;
        };

        match self
            .content
            .update_outcome(&old.content, id, depth + 1, context)
        {
            UpdateOutcome::Updated => {
                *slot.work.borrow_mut() = self.work.clone();

                UpdateOutcome::Updated
            }
            UpdateOutcome::Replaced(made) => {
                *slot.work.borrow_mut() = self.work.clone();
                context.tree().add_component(made, slot);

                UpdateOutcome::Replaced(made)
            }
            UpdateOutcome::Failed => UpdateOutcome::Failed,
        }
    }
}

/// A view-scoped task keyed by a value of type `K`: started on appear, cancelled on disappear,
/// and cancelled and restarted whenever `key` changes.
pub(crate) struct TaskIdNode<K: Clone + PartialEq + 'static> {
    pub(crate) content: View,
    pub(crate) key: Prop<K>,
    pub(crate) work: Rc<dyn Fn(TaskContext)>,
}

struct TaskIdSlot<K: 'static> {
    appeared: Cell<bool>,
    gone: Cell<bool>,
    key_prop: RefCell<Prop<K>>,
    key: RefCell<Option<K>>,
    environment: RefCell<EnvironmentValues>,
    work: RefCell<Rc<dyn Fn(TaskContext)>>,
    active: RefCell<Option<Rc<TaskRun>>>,
    parent_scope: Option<ScopeRef>,
    swapped: State<u64>,
}

impl<K: 'static> TaskIdSlot<K> {
    fn restart(&self) {
        if self.gone.get() {
            return;
        }

        if let Some(previous) = self.active.borrow_mut().take() {
            previous.cancel();
        }

        let work = self.work.borrow().clone();
        let run = match &self.parent_scope {
            Some(scope) => scope.run(|| TaskRun::start(&work)),
            None => Some(TaskRun::start(&work)),
        };

        if let Some(run) = run {
            if self.gone.get() {
                run.cancel();
            } else {
                *self.active.borrow_mut() = Some(run);
            }
        }
    }

    fn cancel(&self) {
        if let Some(active) = self.active.borrow_mut().take() {
            active.cancel();
        }
    }
}

impl<K: Clone + PartialEq + 'static> ViewNode for TaskIdNode<K> {
    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let id = self.content.lower(context);
        let slot = Rc::new(TaskIdSlot {
            appeared: Cell::new(false),
            gone: Cell::new(false),
            key_prop: RefCell::new(self.key.clone()),
            key: RefCell::new(None),
            environment: RefCell::new(context.environment().clone()),
            work: RefCell::new(self.work.clone()),
            active: RefCell::new(None),
            parent_scope: current_scope_ref(),
            swapped: State::new(0),
        });

        context.tree().add_component(id, slot.clone());

        let watching = slot.clone();

        effect(move || {
            watching.swapped.get();

            let (key_prop, env) = (
                watching.key_prop.borrow().clone(),
                watching.environment.borrow().clone(),
            );
            let next = key_prop.get(&env);
            let changed = {
                let mut current = watching.key.borrow_mut();
                let changed = current.as_ref().is_some_and(|prev| *prev != next);

                *current = Some(next);
                changed
            };

            if changed && watching.appeared.get() && !watching.gone.get() {
                untrack(|| watching.restart());
            }
        });

        let appearing = slot.clone();

        queue_lifecycle_action(move || {
            if appearing.gone.get() {
                return;
            }

            appearing.appeared.set(true);
            appearing.restart();
        });

        on_scope_end(move || {
            slot.gone.set(true);
            slot.cancel();
        });

        id
    }

    fn update_outcome(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        depth: usize,
        context: &LowerContext,
    ) -> UpdateOutcome {
        let Some(old) = old
            .as_any()
            .and_then(|old| old.downcast_ref::<TaskIdNode<K>>())
        else {
            return UpdateOutcome::Failed;
        };

        let Some(slot) = context
            .tree()
            .component(id, depth)
            .and_then(|entry| entry.downcast::<TaskIdSlot<K>>().ok())
        else {
            return UpdateOutcome::Failed;
        };

        let outcome = self
            .content
            .update_outcome(&old.content, id, depth + 1, context);

        let target = match outcome {
            UpdateOutcome::Updated => id,
            UpdateOutcome::Replaced(made) => made,
            UpdateOutcome::Failed => return UpdateOutcome::Failed,
        };

        *slot.work.borrow_mut() = self.work.clone();
        *slot.key_prop.borrow_mut() = self.key.clone();
        *slot.environment.borrow_mut() = context.environment().clone();

        if self.key != old.key || self.key.needs_environment() {
            slot.swapped.set(slot.swapped.peek() + 1);
        }

        if matches!(outcome, UpdateOutcome::Replaced(_)) {
            context.tree().add_component(target, slot);
        }

        outcome
    }
}
