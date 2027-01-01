//! Small windows of the system above the one of the application, such as a menu, which
//! can extend past it. They never take the keyboard.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::popup::{
    PopupAnchor, PopupConstraintAdjustment, PopupGravity, PopupNotSupportedError, PopupOptions,
};
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, AvailableSpace, Bounds, Context,
    IntoElement, Pixels, Point, Render, Size, Styled as _, Task, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas,
    size,
};

/// Once the system refused one: X11, macOS and Android have none in GPUI.
static REFUSED: AtomicBool = AtomicBool::new(false);

/// Whether the system may have such windows. Only known for sure once one was asked for.
pub fn may_open() -> bool {
    !cfg!(target_os = "android") && !REFUSED.load(Ordering::Relaxed)
}

/// Where a popup goes from `anchor_rect`, which is in the window it belongs to.
pub struct Place {
    pub anchor_rect: Bounds<Pixels>,
    pub anchor: PopupAnchor,
    pub offset: Point<Pixels>,
    /// How it stays on the screen.
    pub adjustment: PopupConstraintAdjustment,
}

/// Opens a popup of `size`, below and on the right of its anchor if there is room. It is
/// transparent, and closes with `parent`.
pub fn open<V: Render>(
    parent: AnyWindowHandle,
    place: Place,
    size: Size<Pixels>,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> Task<anyhow::Result<WindowHandle<V>>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(Point::default(), size))),
        titlebar: None,
        focus: false,
        kind: WindowKind::AnchoredPopup(PopupOptions {
            parent,
            anchor_rect: place.anchor_rect,
            anchor: place.anchor,
            gravity: PopupGravity::BottomRight,
            constraint_adjustment: place.adjustment,
            offset: place.offset,
            grab: false,
        }),
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some(crate::app_info::APP_ID.into()),
        // Never the active window, but what the user looks at.
        inactive_frame_interval: None,
        ..Default::default()
    };
    let opening = cx.open_window(options, move |window, cx| cx.new(|cx| build(window, cx)));
    cx.spawn(async move |_| {
        let opened = opening.await;
        if let Err(e) = &opened
            && e.is::<PopupNotSupportedError>()
        {
            REFUSED.store(true, Ordering::Relaxed);
        }
        opened
    })
}

/// Measures `element` without drawing it, then gives the size it needs to `then`, in
/// whole pixels, once the window is drawn.
pub fn measured(
    mut element: AnyElement,
    then: impl FnOnce(Size<Pixels>, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    canvas(
        move |_, window, cx| {
            let space = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
            let needed = element.layout_as_root(space, window, cx);
            let needed = size(needed.width.ceil(), needed.height.ceil());
            window.defer(cx, move |window, cx| then(needed, window, cx));
        },
        |_, (), _, _| {},
    )
    .absolute()
}
