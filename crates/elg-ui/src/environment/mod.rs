//! Values inherited down the view tree: set with a modifier, read by the views below.

pub(crate) mod clipboard;
pub(crate) mod environment_ext;
pub(crate) mod prop;
pub(crate) mod system;

use crate::environment::prop::{IntoProp, Prop};
use elg_core::throw_usage;
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;

/// A kind of value of the environment. Keys are told apart by their `NAME` and the type of their
/// value, not by their own type, so a key defined twice with one name is one key.
///
/// ```
/// use elg_ui::{EnvironmentKey, EnvironmentValues};
///
/// struct CompactKey;
///
/// impl EnvironmentKey for CompactKey {
///     type Value = bool;
///     const NAME: &'static str = "myapp.compact";
///     fn default_value(_: &EnvironmentValues) -> bool {
///         false
///     }
/// }
///
/// let mut environment = EnvironmentValues::new();
///
/// assert!(!environment.get::<CompactKey>());
///
/// environment.set::<CompactKey>(true);
///
/// assert!(environment.get::<CompactKey>());
/// ```
pub trait EnvironmentKey: 'static {
    type Value: Clone + 'static;

    /// Stable and unique: the same wherever the key is defined.
    const NAME: &'static str;

    /// The value where none was set.
    fn default_value(environment: &EnvironmentValues) -> Self::Value;
}

/// What identifies a key: its name, and the type of its value so that keys of one name with values
/// of different types never read each other's. Reading also checks the stored type, so a setting
/// of another type under the same name could never be taken for this one.
#[derive(Clone, Copy, PartialEq, Eq)]
struct KeyId {
    name: &'static str,
    value: TypeId,
}

impl KeyId {
    fn of<K: EnvironmentKey>() -> Self {
        Self {
            name: K::NAME,
            value: TypeId::of::<K::Value>(),
        }
    }
}

/// One setting. The list is persistent: setting a key puts an entry in front of the others, so
/// copies made earlier keep what they had.
struct Entry {
    key: KeyId,
    /// A `Prop<K::Value>` that needs no environment.
    value: Rc<dyn Any>,
    next: Option<Rc<Entry>>,
}

/// The environment at one place in the view tree. Copies are cheap, and setting a key on one does
/// not change the others.
#[derive(Clone, Default)]
pub struct EnvironmentValues {
    head: Option<Rc<Entry>>,
}

impl EnvironmentValues {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a value for `K` was explicitly set in this environment.
    pub fn contains<K: EnvironmentKey>(&self) -> bool {
        let id = KeyId::of::<K>();
        let mut entry = self.head.as_deref();

        while let Some(found) = entry {
            if found.key == id {
                return true;
            }
            entry = found.next.as_deref();
        }

        false
    }

    /// The value for `K`: the nearest one set above, else the key's default. A tracked read when
    /// the value was set from state.
    pub fn get<K: EnvironmentKey>(&self) -> K::Value {
        let id = KeyId::of::<K>();
        let mut entry = self.head.as_deref();

        while let Some(found) = entry {
            if found.key == id
                && let Some(prop) = found.value.downcast_ref::<Prop<K::Value>>()
                && let Some(value) = prop.try_get()
            {
                return value;
            }

            entry = found.next.as_deref();
        }

        K::default_value(self)
    }

    /// Sets `K` here and for everything derived from this. A value that depends on the environment
    /// is resolved against this environment as it was before the call, so a key never depends on
    /// itself.
    pub fn set<K: EnvironmentKey>(&mut self, value: impl IntoProp<K::Value>) {
        let resolved = value.into_prop().resolved_in(self);

        self.head = Some(Rc::new(Entry {
            key: KeyId::of::<K>(),
            value: Rc::new(resolved),
            next: self.head.take(),
        }));
    }
}

thread_local! {
    /// The environment of the views being built, while a body runs.
    static CURRENT: RefCell<Option<EnvironmentValues>> = const { RefCell::new(None) };
}

/// Makes `environment` the one [`Environment`] readers capture, until it is dropped.
pub struct EnvironmentScope {
    previous: Option<EnvironmentValues>,
}

impl EnvironmentScope {
    pub fn enter(environment: &EnvironmentValues) -> Self {
        let previous = CURRENT.with(|current| current.replace(Some(environment.clone())));

        Self { previous }
    }
}

impl Drop for EnvironmentScope {
    fn drop(&mut self) {
        let previous = self.previous.take();

        CURRENT.with(|current| *current.borrow_mut() = previous);
    }
}

/// Reads an environment value while views are built: in a component's body, a modifier's body or a
/// style. That is the environment where the view is placed. Reading it is a tracked read, so it can
/// be passed as a reactive argument.
pub struct Environment<K: EnvironmentKey> {
    environment: EnvironmentValues,
    key: PhantomData<K>,
}

impl<K: EnvironmentKey> Environment<K> {
    /// Captures the environment of the views being built.
    ///
    /// Panics with a usage error when no views are being built.
    pub fn new() -> Self {
        let environment = CURRENT.with(|current| current.borrow().clone());

        match environment {
            Some(environment) => Self {
                environment,
                key: PhantomData,
            },
            None => throw_usage("Environment can only be made while views are being built"),
        }
    }

    /// The value in the captured environment.
    pub fn get(&self) -> K::Value {
        self.environment.get::<K>()
    }
}

impl<K: EnvironmentKey> Default for Environment<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: EnvironmentKey> Clone for Environment<K> {
    fn clone(&self) -> Self {
        Self {
            environment: self.environment.clone(),
            key: PhantomData,
        }
    }
}

/// Defines a type-erased style wrapper (`Any*Style`) and its [`EnvironmentKey`] (`*StyleKey`).
macro_rules! define_style_key {
    (
        any = $any:ident,
        key = $key:ident,
        trait = $trait:ident,
        name = $name:literal,
        default = $default:expr,
        any_doc = $any_doc:literal,
        key_doc = $key_doc:literal $(,)?
    ) => {
        #[doc = $any_doc]
        #[derive(Clone)]
        pub struct $any(pub(crate) ::std::rc::Rc<dyn $trait>);

        #[crate::dot_helpers]
        impl $any {
            pub fn new(style: impl $trait) -> Self {
                Self(::std::rc::Rc::new(style))
            }
        }

        #[doc = $key_doc]
        pub struct $key;

        impl $crate::environment::EnvironmentKey for $key {
            type Value = $any;

            const NAME: &'static str = $name;

            fn default_value(_: &$crate::environment::EnvironmentValues) -> $any {
                $any::new($default)
            }
        }
    };
}

pub(crate) use define_style_key;
