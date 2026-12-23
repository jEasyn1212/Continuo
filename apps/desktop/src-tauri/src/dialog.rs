//! The App's native windows, outside the webview: the confirmation of a change, and the field
//! for a secret value or a recovery passphrase. The webview neither draws them nor sees what is
//! typed: a value goes from the field to core in this process and is never part of a command's
//! arguments, its answer, an error or a log.
use continuo_core::{
    v2::contract::{
        display_safe, Assurance, Code, ConfirmationRequest, ExposeSecret, LocalInput, Secret,
        SecretString,
    },
    Result,
};
use std::sync::Arc;

/// Longest line read from a field, as in the terminal.
const LIMIT: usize = 4096;

/// What the App asks the person outside the webview.
pub trait Dialog: Send + Sync {
    /// Show `request`; true only when the person pressed confirm in it.
    fn ask(&self, request: &ConfirmationRequest) -> bool;
    /// Read one line into a field that does not show it; `None` when the person closed it.
    fn read(&self, question: Question) -> Option<Secret>;
}

/// A window with one hidden field.
pub struct Question {
    pub title: String,
    pub text: String,
    /// A new passphrase, shown above the field this once.
    pub shown: Option<SecretString>,
}

/// The secure input of the App: every answer comes from a native field.
pub struct Typed(pub Arc<dyn Dialog>);

impl Typed {
    /// Ask until `check` has nothing to say about the answer, or the person closes the window.
    /// What `check` says replaces the first line; it never repeats what was typed.
    fn line(
        &self,
        question: impl Fn() -> Question,
        check: impl Fn(&[u8]) -> Option<&'static str>,
    ) -> Result<Secret> {
        let mut wrong = None;
        loop {
            let mut question = question();
            if let Some(wrong) = wrong {
                question.text = format!("{wrong}\n\n{}", question.text);
            }
            let Some(mut typed) = self.0.read(question) else {
                return Err(Code::ConfirmationDeclined.err("nothing was typed"));
            };
            // Pasted lines often bring the end of the line with them.
            while matches!(typed.last(), Some(b'\n' | b'\r')) {
                typed.pop();
            }
            wrong = match typed.as_slice() {
                [] => Some("还没有输入。"),
                all if all.len() > LIMIT => Some("太长了，最多 4096 个字节。"),
                all if all.iter().any(|b| matches!(b, b'\n' | b'\r' | 0)) => {
                    Some("只能是一行，中间不能换行。")
                }
                all => check(all),
            };
            if wrong.is_none() {
                return Ok(typed);
            }
        }
    }
}

fn text(typed: Secret) -> Result<SecretString> {
    std::str::from_utf8(&typed)
        .map(|text| SecretString::from(text.to_owned()))
        .map_err(|_| Code::InvalidParams.err("the passphrase must be UTF-8 text"))
}

impl LocalInput for Typed {
    fn retype(&self, displayed_once: &SecretString) -> Result<SecretString> {
        let typed = self.line(
            || Question {
                title: "记下恢复口令，再输入一遍".into(),
                text: "换新电脑，或者这台电脑丢了，要靠它才能解开密钥和加密内容。\
                       口令只显示这一次，请抄下来或存进密码管理器，和这台电脑分开保管。\
                       输入一致后才会生效。"
                    .into(),
                shown: Some(displayed_once.clone()),
            },
            |typed| {
                (typed != displayed_once.expose_secret().as_bytes())
                    .then_some("和显示的口令不一样，再输一遍。")
            },
        )?;
        text(typed)
    }

    fn passphrase(&self) -> Result<SecretString> {
        let typed = self.line(
            || Question {
                title: "输入恢复口令".into(),
                text:
                    "就是第一台电脑上创建知识库时记下的那一串。它只用来在这台电脑上解开恢复私钥，\
                       不会保存，也不会发出去。"
                        .into(),
                shown: None,
            },
            |_| None,
        )?;
        text(typed)
    }

    fn value(&self, id: &str) -> Result<Secret> {
        self.line(
            || Question {
                title: format!("填写密钥「{}」", display_safe(id)),
                text: "粘贴或输入它的值。输入时不显示内容；它只在这台电脑上加密保存，\
                       发布以后别的设备才能用。"
                    .into(),
                shown: None,
            },
            |_| None,
        )
    }
}

/// What the native dialog shows, from core's request only.
pub struct DialogText {
    pub title: String,
    pub text: String,
    /// In a scrolling box below the text: digests and whatever else somebody may compare.
    pub details: String,
}

pub fn dialog_text(request: &ConfirmationRequest) -> DialogText {
    let shown = request.text();
    let mut text = shown.body.join("\n");
    text.push_str(&format!("\n\n确认码 {}", request.code()));
    if request.assurance == Assurance::Owner {
        text.push_str(
            "\n点「确认」后 macOS 会要求 Touch ID 或登录密码；系统框里应显示同一个确认码，否则请取消。",
        );
    }
    DialogText {
        title: format!("确认「{}」？", request.title),
        text,
        details: format!("详情\n{}", shown.details.join("\n")),
    }
}

/// `NSAlert` on the main thread; the calling worker waits for the answer.
#[cfg(target_os = "macos")]
pub struct Alert(pub tauri::AppHandle);

#[cfg(target_os = "macos")]
impl Alert {
    /// `show` on the main thread, where AppKit draws; `None` when the App is going away.
    fn on_main<T: Send + 'static>(&self, show: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        self.0
            .run_on_main_thread(move || {
                let _ = tx.send(show());
            })
            .ok()?;
        rx.recv().ok()
    }
}

#[cfg(target_os = "macos")]
impl Dialog for Alert {
    fn ask(&self, request: &ConfirmationRequest) -> bool {
        let shown = dialog_text(request);
        self.on_main(move || alert(&shown)).unwrap_or(false)
    }

    fn read(&self, question: Question) -> Option<Secret> {
        self.on_main(move || field(&question)).flatten()
    }
}

#[cfg(target_os = "macos")]
fn alert(shown: &DialogText) -> bool {
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSAlert, NSAlertSecondButtonReturn, NSAlertStyle, NSBorderType, NSFont, NSScrollView,
        NSTextView,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str(&shown.title));
    alert.setInformativeText(&NSString::from_str(&shown.text));
    // Read-only text the person can scroll through and copy from, however long it is.
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(420.0, 110.0));
    let details = NSTextView::initWithFrame(NSTextView::alloc(mtm), frame);
    details.setEditable(false);
    details.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    details.setString(&NSString::from_str(&shown.details));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setBorderType(NSBorderType::BezelBorder);
    scroll.setHasVerticalScroller(true);
    scroll.setDocumentView(Some(&details));
    alert.setAccessoryView(Some(&scroll));
    // "取消" comes first, so Return cancels; confirming takes a click on "确认".
    alert.addButtonWithTitle(&NSString::from_str("取消"));
    alert.addButtonWithTitle(&NSString::from_str("确认"));
    alert.runModal() == NSAlertSecondButtonReturn
}

/// A window with a secure text field: macOS shows dots, keeps other programs from reading the
/// keys, and offers no completion.
#[cfg(target_os = "macos")]
fn field(question: &Question) -> Option<Secret> {
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSFont, NSSecureTextField, NSTextField,
        NSView,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    const WIDTH: f64 = 420.0;
    let rect = |y, height| NSRect::new(NSPoint::new(0.0, y), NSSize::new(WIDTH, height));
    let mtm = MainThreadMarker::new()?;
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Informational);
    alert.setMessageText(&NSString::from_str(&question.title));
    alert.setInformativeText(&NSString::from_str(&question.text));
    let input = NSSecureTextField::initWithFrame(NSSecureTextField::alloc(mtm), rect(0.0, 24.0));
    let height = if question.shown.is_some() { 54.0 } else { 24.0 };
    let view = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, height));
    if let Some(shown) = &question.shown {
        let label = NSTextField::labelWithString(&NSString::from_str(shown.expose_secret()), mtm);
        label.setFrame(rect(32.0, 20.0));
        // It can be copied into a password manager.
        label.setSelectable(true);
        label.setFont(NSFont::userFixedPitchFontOfSize(12.0).as_deref());
        view.addSubview(&label);
    }
    view.addSubview(&input);
    alert.setAccessoryView(Some(&view));
    alert.addButtonWithTitle(&NSString::from_str("继续"));
    let cancel = alert.addButtonWithTitle(&NSString::from_str("取消"));
    cancel.setKeyEquivalent(&NSString::from_str("\u{1b}"));
    alert.layout();
    alert.window().setInitialFirstResponder(Some(&input));
    let go = alert.runModal() == NSAlertFirstButtonReturn;
    let typed = go.then(|| Secret::new(input.stringValue().to_string().into_bytes()));
    input.setStringValue(&NSString::new());
    typed
}

/// Outside macOS the App has no native dialog yet, so it never confirms (the CLI can, for
/// plans that only need presence).
#[cfg(not(target_os = "macos"))]
pub struct Alert;

#[cfg(not(target_os = "macos"))]
impl Dialog for Alert {
    fn ask(&self, _: &ConfirmationRequest) -> bool {
        false
    }

    fn read(&self, _: Question) -> Option<Secret> {
        None
    }
}
