//! OS-owned notifications. Activation opens a progress view, never the file.
use super::*;
use tauri::AppHandle;

fn view(app: AppHandle, id: i64) {
    tauri::async_runtime::spawn_blocking(move || {
        let _ = windows::open(&app.state::<Shared>(), id, false);
    });
}

fn escape(name: &str) -> String {
    name.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn send(app: AppHandle, id: i64, name: String, success: bool) {
    let title = if success {
        "Download complete"
    } else {
        "Download failed"
    };
    #[cfg(windows)]
    tauri::async_runtime::spawn_blocking(move || {
        if toast(app, id, title, &name).is_err() {
            eprintln!("Desktop notification unavailable");
        }
    });
    #[cfg(target_os = "linux")]
    linux::send(app, id, title, name);
}

#[cfg(windows)]
fn toast(app: AppHandle, id: i64, title: &str, name: &str) -> R<()> {
    use ::windows::{
        core::{IInspectable, HSTRING},
        Foundation::TypedEventHandler,
        UI::Notifications::{NotificationSetting, ToastNotification, ToastNotificationManager},
    };
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};

    // Standalone desktop builds also need their own identity in Windows Settings.
    let identity = &app.config().identifier;
    let key = format!(r"Software\Classes\AppUserModelId\{identity}");
    let (reg, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(key)?;
    reg.set_value("DisplayName", &"Hyper")?;
    let notifier =
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(identity.as_str()))?;
    if notifier.Setting()? != NotificationSetting::Enabled {
        return Ok(());
    }
    let toast = ToastNotification::CreateToastNotification(&content(title, name)?)?;
    toast.SetTag(&HSTRING::from(format!("{id:x}")))?;
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
        move |_, _| {
            view(app.clone(), id);
            Ok(())
        },
    ))?;
    notifier.Show(&toast)?;
    Ok(())
}

#[cfg(windows)]
fn content(title: &str, name: &str) -> R<::windows::Data::Xml::Dom::XmlDocument> {
    use ::windows::{core::HSTRING, Data::Xml::Dom::XmlDocument};
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{title}</text><text>{}</text></binding></visual><actions><action content="View download" arguments="view"/></actions></toast>"#,
        escape(name)
    )))?;
    Ok(xml)
}

#[cfg(all(windows, test))]
#[test]
fn toast_content_includes_only_status_filename_and_view_action() -> R<()> {
    use ::windows::UI::Notifications::ToastNotification;
    for title in ["Download complete", "Download failed"] {
        let toast = ToastNotification::CreateToastNotification(&content(title, "A & B.txt")?)?;
        let xml = toast.Content()?.GetXml()?.to_string();
        assert!(xml.contains(title) && xml.contains("A &amp; B.txt"));
        assert!(xml.contains("View download"));
        assert!(!xml.contains("protocol"));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use futures_lite::StreamExt;
    use tokio::sync::mpsc;
    use zbus::{zvariant::Value, Connection, Proxy};

    type Notice = (i64, &'static str, String);

    pub fn send(app: AppHandle, id: i64, title: &'static str, name: String) {
        // One connection and one pair of signal subscriptions per desktop session.
        static SENDER: Mutex<Option<mpsc::Sender<Notice>>> = Mutex::new(None);
        let mut guard = SENDER.lock().unwrap();
        if guard.as_ref().is_none_or(mpsc::Sender::is_closed) {
            let (tx, rx) = mpsc::channel(128);
            *guard = Some(tx);
            tauri::async_runtime::spawn(async move {
                if listen(app, rx).await.is_err() {
                    eprintln!("Desktop notification service unavailable");
                }
            });
        }
        let _ = guard.as_ref().unwrap().try_send((id, title, name));
    }

    async fn listen(app: AppHandle, mut rx: mpsc::Receiver<Notice>) -> R<()> {
        const SERVICE: &str = "org.freedesktop.Notifications";
        let bus = Connection::session().await?;
        let proxy = Proxy::new(&bus, SERVICE, "/org/freedesktop/Notifications", SERVICE).await?;
        let caps: Vec<String> = proxy.call("GetCapabilities", &()).await?;
        let actions = if caps.iter().any(|c| c == "actions") {
            vec!["view", "View download"]
        } else {
            vec![]
        };
        let mut invoked = proxy.receive_signal("ActionInvoked").await?;
        let mut closed = proxy.receive_signal("NotificationClosed").await?;
        let mut pending = HashMap::new();
        loop {
            tokio::select! {
                Some((id, title, name)) = rx.recv() => {
                    let body = if caps.iter().any(|c| c == "body-markup") { escape(&name) } else { name };
                    let hints = HashMap::<&str, Value<'_>>::new();
                    let key: u32 = proxy.call("Notify", &("Hyper", 0u32, "", title, body, &actions, hints, -1i32)).await?;
                    if !actions.is_empty() {
                        pending.insert(key, id);
                    }
                }
                msg = invoked.next() => {
                    let Some(msg) = msg else { break };
                    let (key, action): (u32, String) = msg.body().deserialize()?;
                    if action == "view" {
                        if let Some(id) = pending.remove(&key) {
                            view(app.clone(), id);
                        }
                    }
                }
                msg = closed.next() => {
                    let Some(msg) = msg else { break };
                    let (key, _): (u32, u32) = msg.body().deserialize()?;
                    pending.remove(&key);
                }
            }
        }
        Ok(())
    }
}
