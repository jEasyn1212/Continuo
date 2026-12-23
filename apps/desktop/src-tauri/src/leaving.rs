//! What a person typed and did not save is gone when the App goes, so closing the window and
//! quitting ask first. Tauri reports a window that is closing. Quitting (Cmd+Q, the Dock,
//! logging out) it does not: AppKit asks the application's delegate, and tao's has no answer,
//! so it gets one here.
use std::sync::atomic::{AtomicU32, Ordering};

static DRAFTS: AtomicU32 = AtomicU32::new(0);

/// How many editors hold something unsaved. The webview says only the number: neither what was
/// typed nor text for the dialog.
#[tauri::command]
pub fn drafts(count: u32) {
    DRAFTS.store(count, Ordering::SeqCst);
}

/// On the main thread, before the App goes: false when the person stays with a draft.
pub fn may_leave() -> bool {
    match DRAFTS.load(Ordering::SeqCst) {
        0 => true,
        count => give_up(count),
    }
}

#[cfg(all(target_os = "macos", not(test)))]
fn give_up(count: u32) -> bool {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn, NSAlertStyle};
    use objc2_foundation::NSString;
    let Some(mtm) = MainThreadMarker::new() else {
        return true;
    };
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str("放弃没保存的修改？"));
    alert.setInformativeText(&NSString::from_str(&format!(
        "有 {count} 处修改还没保存，退出后会丢失。"
    )));
    // The first button is the one Return presses.
    alert.addButtonWithTitle(&NSString::from_str("继续编辑"));
    alert.addButtonWithTitle(&NSString::from_str("放弃修改"));
    alert.runModal() == NSAlertSecondButtonReturn
}

/// No native dialog here yet; the webview's own question still covers leaving a page.
#[cfg(all(not(target_os = "macos"), not(test)))]
fn give_up(_: u32) -> bool {
    true
}

/// Let `class`, the application delegate's, answer AppKit before quitting.
#[cfg(target_os = "macos")]
fn answer_quit(class: &'static objc2::runtime::AnyClass) -> bool {
    use objc2::{
        ffi::class_addMethod,
        runtime::{AnyClass, AnyObject, Imp, Sel},
        sel,
    };
    use objc2_app_kit::NSApplicationTerminateReply as Reply;
    extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> Reply {
        match may_leave() {
            true => Reply::TerminateNow,
            false => Reply::TerminateCancel,
        }
    }
    type Method = extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> Reply;
    // SAFETY: the function has the signature of `applicationShouldTerminate:`, which the
    // encoding repeats: an unsigned integer from an object. An existing method stays.
    unsafe {
        class_addMethod(
            class as *const AnyClass as *mut AnyClass,
            sel!(applicationShouldTerminate:),
            std::mem::transmute::<Method, Imp>(should_terminate),
            c"Q@:@".as_ptr(),
        )
        .as_bool()
    }
}

/// Once the application has its delegate.
#[cfg(target_os = "macos")]
pub fn guard_quit() {
    use objc2::{runtime::AnyObject, MainThreadMarker};
    use objc2_app_kit::NSApplication;
    let delegate = MainThreadMarker::new()
        .map(NSApplication::sharedApplication)
        .and_then(|app| app.delegate());
    if let Some(delegate) = delegate {
        let delegate: &AnyObject = (*delegate).as_ref();
        answer_quit(delegate.class());
    }
}

#[cfg(test)]
thread_local! {
    static ANSWERS: std::cell::RefCell<Vec<bool>> = const { std::cell::RefCell::new(Vec::new()) };
}
#[cfg(test)]
fn give_up(_: u32) -> bool {
    ANSWERS.with(|a| a.borrow_mut().pop().expect("nobody should be asked"))
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use objc2::{
        msg_send, runtime::AnyObject, runtime::ClassBuilder, runtime::NSObject, ClassType,
    };

    /// AppKit's question to a delegate like tao's: only a draft makes it ask the person.
    #[test]
    fn quitting_asks_only_about_drafts_and_stays_when_told_to() {
        let class = ClassBuilder::new(c"ContinuoTestDelegate", NSObject::class())
            .unwrap()
            .register();
        assert!(answer_quit(class));
        assert!(!answer_quit(class), "an answer that is there already stays");
        let delegate: objc2::rc::Retained<AnyObject> = unsafe { msg_send![class, new] };
        let reply = || -> usize {
            let nobody: *mut AnyObject = std::ptr::null_mut();
            unsafe { msg_send![&*delegate, applicationShouldTerminate: nobody] }
        };
        let (cancel, now) = (0, 1);
        assert_eq!(reply(), now);
        drafts(2);
        ANSWERS.with(|a| *a.borrow_mut() = vec![true, false]);
        assert_eq!(reply(), cancel);
        assert_eq!(reply(), now);
        drafts(0);
        assert_eq!(reply(), now, "saved or given up: nothing to ask");
    }
}
