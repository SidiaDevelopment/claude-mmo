//! Places the window. The engine has no option for this, so the window is
//! found by a title that is unique for a moment.

use engine::Context;

#[cfg(windows)]
pub fn place(ctx: &Context, title: &str, (x, y): (i32, i32)) {
    use winsafe::{co::SWP, HwndPlace, HWND, POINT, SIZE};

    let unique = format!("{title} [{}]", std::process::id());
    ctx.set_window_title(&unique);
    let flags = SWP::NOSIZE | SWP::NOZORDER | SWP::NOACTIVATE;
    let result = HWND::FindWindow(None, Some(&unique)).map(|window| {
        window.map(|w| w.SetWindowPos(HwndPlace::None, POINT { x, y }, SIZE::default(), flags))
    });
    if !matches!(result, Ok(Some(Ok(())))) {
        tracing::warn!("could not place the window");
    }
    ctx.set_window_title(title);
}

#[cfg(not(windows))]
pub fn place(_: &Context, _: &str, _: (i32, i32)) {
    tracing::warn!("--position only works on Windows");
}
