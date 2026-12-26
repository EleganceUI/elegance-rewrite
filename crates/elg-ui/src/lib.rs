//! The view layer: views, the elements they are mounted as, layout, and the dispatch of input to
//! them.

// The attribute names `::elg_ui`, the crate it is used in.
extern crate self as elg_ui;

use eleganceui_macros::dot_helpers;

mod accessibility;
mod controls;
mod environment;
mod events;
mod floating;
mod graphics;
mod keymap;
mod layout;
mod menus;
mod navigation;
mod scroll;
mod stacks;
mod styles;
mod text;
mod tree;
mod view;
mod window;

pub use accessibility::inspect::{
    BoxMetrics, DETAIL_LIMIT, InspectBadges, InspectRow, InspectedTree, Inspection,
    LayoutGuideKind, detail_of,
};
pub use accessibility::{
    AccessNode, AccessRole, AccessTarget, AccessTree, AccessibilityAction, AccessibilityActionKind,
    AccessibilityExt, AccessibilityInfo, AccessibilitySpec, ToggleState, access_id,
    build_accessibility_tree, element_of_access_id, perform_access_request,
};
pub use controls::button::{
    AnyButtonStyle, BorderedButtonStyle, Button, ButtonConfiguration, ButtonExt, ButtonStyle,
    ButtonStyleKey, IntoLabel, PlainButtonStyle, ProminentButtonStyle,
};
pub use controls::checkbox::{
    AnyCheckboxStyle, BoxCheckboxStyle, Checkbox, CheckboxConfiguration, CheckboxExt,
    CheckboxStyle, CheckboxStyleKey,
};
pub use controls::color_picker::{
    AnyColorPickerStyle, ColorPicker, ColorPickerConfiguration, ColorPickerExt, ColorPickerStyle,
    ColorPickerStyleKey, DefaultColorPickerStyle,
};
pub use controls::combo_box::{
    AnyComboBoxStyle, ComboBox, ComboBoxConfiguration, ComboBoxExt, ComboBoxStyle,
    ComboBoxStyleKey, DefaultComboBoxStyle,
};
pub use controls::control::IntoBinding;
pub use controls::disclosure::{
    AnyDisclosureGroupStyle, DefaultDisclosureGroupStyle, DisclosureGroup,
    DisclosureGroupConfiguration, DisclosureGroupExt, DisclosureGroupStyle,
    DisclosureGroupStyleKey,
};
pub use controls::link::{
    AnyLinkStyle, DefaultLinkStyle, Link, LinkConfiguration, LinkExt, LinkStyle, LinkStyleKey,
    OpenUrlHandler, OpenUrlKey, PlainLinkStyle,
};
pub use controls::number_input::{
    AnyNumberInputStyle, BoxNumberInputStyle, NumberInput, NumberInputConfiguration,
    NumberInputExt, NumberInputStyle, NumberInputStyleKey, PlainNumberInputStyle, default_format,
    default_parse,
};
pub use controls::picker::{
    AnyPickerStyle, Picker, PickerConfiguration, PickerExt, PickerStyle, PickerStyleKey,
    RadioPickerStyle, SegmentedPickerStyle,
};
pub use controls::progress::{
    AnyProgressStyle, CircularProgressStyle, DefaultProgressStyle, LinearProgressStyle, Progress,
    ProgressConfiguration, ProgressExt, ProgressStyle, ProgressStyleKey, RING_PERIOD,
};
pub use controls::range_slider::{
    AnyRangeSliderStyle, KnobRangeSliderStyle, RangeSlider, RangeSliderConfiguration,
    RangeSliderExt, RangeSliderStyle, RangeSliderStyleKey, RangeThumb,
};
pub use controls::row_selection::{
    AnyRowStyle, HighlightRowStyle, PlainRowStyle, RowConfiguration, RowSelectedKey, RowStyle,
    RowStyleExt, RowStyleKey, Selection, SelectionExt, SelectionKey, SelectionOptions,
};
pub use controls::separator::Separator;
pub use controls::slider::{
    AnySliderStyle, KnobSliderStyle, Slider, SliderConfiguration, SliderExt, SliderStyle,
    SliderStyleKey,
};
pub use controls::stepper::{
    AnyStepperStyle, DefaultStepperStyle, Stepper, StepperConfiguration, StepperExt, StepperStyle,
    StepperStyleKey,
};
pub use controls::table::{
    AnyTableStyle, DefaultTableStyle, SortOrder, Table, TableColumn, TableConfiguration, TableExt,
    TableSort, TableStyle, TableStyleKey, TableWidth,
};
pub use controls::tabs::{
    AnyTabViewStyle, Tab, TabPlacement, TabView, TabViewConfiguration, TabViewExt, TabViewStyle,
    TabViewStyleKey, UnderlineTabViewStyle,
};
pub use controls::toggle::{
    AnyToggleStyle, SwitchToggleStyle, Toggle, ToggleConfiguration, ToggleExt, ToggleStyle,
    ToggleStyleKey,
};
pub use elg_geometry::{LayoutDirection, SafeAreaInsets};
pub use elg_media::{FeedSender, VideoFeed};
pub use elg_platform::PointerSource;
pub use elg_text::TextDirection;
pub use environment::clipboard::{ClipboardBackend, ClipboardHandle, ClipboardImage, ClipboardKey};
pub use environment::environment_ext::{EnvironmentExt, EnvironmentModifier};
pub use environment::prop::{IntoProp, Number, Prop};
pub use environment::system::{
    DynamicTypeScaleKey, LayoutDirectionKey, ReducedMotionKey, SafeAreaInsetsKey, TextScaleKey,
};
pub use environment::{Environment, EnvironmentKey, EnvironmentScope, EnvironmentValues};
pub use events::dispatcher::{EventDispatcher, KeyTaken};
pub use events::drop::{DropExt, DropOptions};
pub use events::event_element::{DisabledKey, HoverDelayKey};
pub use events::focus::{
    FocusHandle, FocusKey, FocusManager, FocusScopeKey, FocusVisibleKey, SavedFocus, TextInputState,
};
pub use events::focus_ring::{FocusRingKey, FocusRingStyle, FocusRingTokens};
pub use events::focus_scope::{FocusExt, FocusScopeOptions, FocusTrapOptions};
pub use events::gestures::{
    DragEvent, DragGesture, DragOptions, Gesture, LongPressGesture, LongPressOptions,
    MagnifyGesture, PhasedGesture, RotateGesture, TwoFingerDoubleTapGesture,
};
pub use events::handlers::EventExt;
pub use events::target::{EventBinding, EventTarget};
pub use events::{
    ClickEvent, ClickOptions, EventHandler, EventPhase, EventResult, FocusRole, GestureOptions,
    GesturePriority, GestureRecognizer, HoverDelay, KeyEvent, KeyKind, MagnifyEvent, PointerEvent,
    PointerKind, PointerStyle, RotateEvent, ScrollEvent, TextInputEvent,
};
pub use floating::alert::{
    AlertAction, AlertConfiguration, AlertExt, AlertOptions, AlertRole, AlertStyle, AlertStyleKey,
    AnyAlertStyle, DefaultAlertStyle,
};
pub use floating::floating_layer::{
    ContainerLayerKey, FloatingContainerExt, FloatingLayer, FloatingLayerKey, Inlay, MenuLevelKey,
    SheetInFront, window_layer,
};
pub use floating::floating_view::FloatingExt;
pub use floating::opened_from::{OpenedFrom, OpenedFromKey};
pub use floating::popover::{
    AnyPopoverStyle, DefaultPopoverStyle, PlainPopoverStyle, PopoverConfiguration, PopoverExt,
    PopoverOptions, PopoverStyle, PopoverStyleKey,
};
pub use floating::popup_host::{PopupHost, PopupHostKey, PopupRequest};
pub use floating::sheet::{
    AnySheetStyle, DefaultSheetStyle, PlainSheetStyle, SheetConfiguration, SheetExt, SheetOptions,
    SheetStyle, SheetStyleKey,
};
pub use floating::tooltip::{
    AnyTooltipStyle, DefaultTooltipStyle, PlainTooltipStyle, TooltipConfiguration, TooltipExt,
    TooltipOptions, TooltipStyle, TooltipStyleKey,
};
pub use floating::{
    FloatingAlignment, FloatingBoundary, FloatingDismiss, FloatingEdge, FloatingOptions,
    FloatingOverflow, FloatingPlacement, FloatingSide, PopupMotion, place_floating,
};
pub use graphics::async_image::{
    AsyncImageOptions, AsyncImagePhase, ImageCacheOptions, async_image, async_image_with,
    clear_image_cache, set_image_cache,
};
pub use graphics::canvas::{GraphicsContext, canvas};
pub use graphics::decoration::{
    BackdropExt, BackdropOptions, DecorationExt, DecorationOptions, FillMask, IntoMask, ViewMask,
};
pub use graphics::effects::{
    AnchorOptions, BlurOptions, ColorFilter, Effects, EffectsExt, FewerEffectsKey, ShadowOptions,
};
pub use graphics::icon::{Icon, icon};
pub use graphics::icons::{
    IconFont, IconFontDownloads, IconNames, IconSetOptions, IconVariant, register_icon_fonts,
    register_icon_set, set_default_icon_set,
};
pub use graphics::image::{Image, Label};
pub use graphics::keyframes::{
    CubicKeyframe, KeyframeAnimatorExt, KeyframeAnimatorOptions, KeyframeTrack, LinearKeyframe,
    MoveKeyframe, SpringKeyframe, keyframe_tracks_from_views,
};
pub use graphics::paint::DisplayList;
pub use graphics::raster::{
    ImageInfo, ImageLimits, ImageSource, decode_image, max_texture_side, probe_image,
    set_max_texture_side,
};
pub use graphics::shapes::{
    Capsule, Circle, IntoShape, PathShapeOptions, Rectangle, Shape, ShapeExt,
};
pub use graphics::video::{CameraView, GpuImageView, VideoControls, VideoFeedView, VideoView};
pub use keymap::{KeyBinding, KeyContext, KeySequence, Keymap, KeymapError};
pub use layout::container::{CachedLayout, ContainerLayout, cached_container, container};
pub use layout::layout_value::{LayoutKey, LayoutValueExt};
pub use layout::modifiers::{
    AspectRatioOptions, ContentMode, FlexibleFrameOptions, FrameOptions, LayoutChild,
    LayoutModifier, PaddingOptions, ViewExt,
};
pub use layout::size_observer::SizeObserverExt;
pub use layout::{DEFAULT_STACK_SPACING, Layout, aligned_position, aligned_position_in};
pub use menus::menu::{
    AnyMenuStyle, ContextMenuExt, ContextMenuOptions, DefaultMenuStyle, Menu, MenuButton,
    MenuButtonOptions, MenuConfiguration, MenuItem, MenuItemConfiguration, MenuStyle, MenuStyleExt,
    MenuStyleKey, PlainMenuStyle, Submenu,
};
pub use menus::menu_bar::{
    KeyboardShortcut, MenuBar, MenuBarItem, MenuBarKey, MenuBarPlacement, MenuBarView,
    MenuItemShown, MenuRequest, MenuRole, MenuSource, edit_key, find_menu_item, match_shortcut,
    menu_bar_view, resolve_menus, shortcut_text, standard_shortcut,
};
pub use menus::menu_bar_style::{
    DefaultMenuBarStyle, MenuBarConfiguration, MenuBarStyle, MenuBarTitleConfiguration,
};
pub use menus::menu_picker::MenuPickerStyle;
pub use navigation::navigation_style::{
    AnyNavigationStackStyle, BarNavigationStackStyle, BarNavigationStackStyleOptions,
    NavigationStackConfiguration, NavigationStackStyle, NavigationStackStyleExt,
    NavigationStackStyleKey, PlainNavigationStackStyle,
};
pub use navigation::split::{
    ColumnWidth, HSplitView, NavigationSplitView, NavigationSplitViewOptions, PaneExt,
    SplitViewOptions, VSplitView,
};
pub use navigation::{NavigationStack, NavigationStackOptions, PageTransition, RouteTitle};
pub use scroll::{ScrollAxes, ScrollPosition, ScrollView};
pub use stacks::flow::{HFlow, HFlowLayout, VFlow, VFlowLayout};
pub use stacks::grid::{GridItem, GridKind, GridTrack, grid_tracks_length, resolve_grid_tracks};
pub use stacks::grid_view::{Grid, GridCell, GridExt, GridRow, HGrid, VGrid};
pub use stacks::lazy::{LazyHStack, LazyVStack, StackSeparators};
pub use stacks::{HStack, HStackLayout, Spacer, VStack, VStackLayout, ZStack, ZStackLayout};
pub use styles::theme::{
    BlurTokens, ColorScheme, ColorSchemeKey, ForegroundKey, Theme, ThemeBlur, ThemeColor,
    ThemeColors, ThemeKey, TintExt, TintKey,
};
pub use styles::tokens::{
    FillLayer, ShadowToken, Token, TokenKind, TokenSet, TokenValue, Tokens, TokensExt, TokensKey,
};
pub use text::font::{Font, FontExt, FontKey, Fonts, FontsKey, Weight};
pub use text::run_style::{RunStyle, TextRun, TextSpan};
pub use text::selection::SelectionSlot;
pub use text::sources::{
    register_emoji_font_data, register_emoji_font_file, register_font_data, register_font_file,
    register_font_url,
};
pub use text::styled_text::StyledText;
pub use text::text_field::{
    AnyTextFieldStyle, PlainTextFieldStyle, RoundedBorderTextFieldStyle, TextArea, TextEdit,
    TextField, TextFieldConfiguration, TextFieldExt, TextFieldStyle, TextFieldStyleKey,
    TextSelection,
};
pub use text::typography::{
    FontFeaturesKey, ItalicKey, LineHeight, LineHeightKey, LineLimitKey, LineSpacingKey,
    StrikethroughKey, TextAlignmentKey, TextExt, TrackingKey, TruncationModeKey, UnderlineKey,
};
pub use text::{
    Text, TextAlignment, TextFontFeature as FontFeature, TextTruncationMode as TruncationMode,
};
pub use tree::frame::{Frame, build_frame};
pub use tree::{Change, DispatchGuard, ElementId, ElementKind, Tree, TreeRef, WeakTreeRef};
pub use view::branch::If;
pub use view::foreach::{ForEach, IntoItemKey, ItemKey};
pub use view::lifecycle::LifecycleExt;
pub use view::transition::{
    AnimationValue, ImplicitAnimationExt, LayoutAnimationExt, TransitionExt, Watch,
};
pub use view::view_modifier::{
    DecorationModifier, DecorationPlacement, EffectModifier, EventModifier, Handler,
    ModifierProtocolsExt, ViewModifier, ViewModifierExt,
};
pub use view::when::when;
pub use view::{Component, Group, IntoView, LowerContext, Mount, View, ViewNode};
pub use window::window_controls::{WindowControls, WindowControlsStyle};
pub use window::window_host::{WindowHost, WindowKey, WindowRef};
