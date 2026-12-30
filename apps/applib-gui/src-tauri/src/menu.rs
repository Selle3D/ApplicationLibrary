//! The menu of a right click. WebView2 offers what a browser would, such as sharing the
//! page's address, which leads nowhere outside this window. Only what is of use is left.

#![allow(unsafe_code)]

use tauri::WebviewWindow;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2_11, ICoreWebView2ContextMenuItemCollection,
};
use webview2_com::{ContextMenuRequestedEventHandler, take_pwstr};
use windows_core::{Interface, PWSTR, Result};

/// By WebView2's own names, which are the same in every language.
const KEPT: [&str; 7] = [
    "reload",
    "undo",
    "redo",
    "cut",
    "copy",
    "paste",
    "selectAll",
];

/// Without it the window works all the same, with the whole menu.
pub fn tidy(window: &WebviewWindow) {
    let _ = window.with_webview(|view| {
        // SAFETY: called on the window's own thread, with a controller that lives as long as it.
        let _ = unsafe {
            view.controller()
                .CoreWebView2()
                .and_then(|w| w.cast::<ICoreWebView2_11>())
                .and_then(|w| {
                    let handler = ContextMenuRequestedEventHandler::create(Box::new(|_, args| {
                        let Some(args) = args else { return Ok(()) };
                        if keep(&args.MenuItems()?)? == 0 {
                            args.SetHandled(true)?;
                        }
                        Ok(())
                    }));
                    w.add_ContextMenuRequested(&handler, &mut 0)
                })
        };
    });
}

/// Takes the rest away, the lines between them too, and tells how many are left.
///
/// # Safety
/// `items` must be those of a menu that is being asked for, on the window's thread.
unsafe fn keep(items: &ICoreWebView2ContextMenuItemCollection) -> Result<u32> {
    let (mut count, mut left) = (0, 0);
    // SAFETY: the pointers are to locals, and `take_pwstr` frees the name it is given.
    unsafe {
        items.Count(&mut count)?;
        // From the last, as removing one moves those after it.
        for i in (0..count).rev() {
            let mut name = PWSTR::null();
            items.GetValueAtIndex(i)?.Name(&mut name)?;
            if KEPT.contains(&take_pwstr(name).as_str()) {
                left += 1;
            } else {
                items.RemoveValueAtIndex(i)?;
            }
        }
    }
    Ok(left)
}
