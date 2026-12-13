//! Avisos do Windows (toast) como os do G HUB: "DPI do dispositivo definido em 20000".
//!
//! No Windows o aviso sai pela API nativa de notificações (WinRT), sem abrir outro processo. O app aparece
//! como "Logi Hub" (o nome é registrado em HKCU\Software\Classes\AppUserModelId). Se a chamada nativa
//! falhar, um PowerShell 5.1 fica aberto lendo linhas `título<TAB>texto` e mostra cada uma como toast
//! (o jeito antigo, mantido como reserva). Fora do Windows o aviso só é escrito no terminal.

use std::io::Write;
use std::process::{Child, ChildStdin};

#[cfg_attr(not(windows), allow(dead_code))]
pub const APP_NAME: &str = "Logi Hub";
#[cfg(windows)]
const APP_ID: &str = "LogiHub";

pub fn dpi_text(dpi: u16) -> String {
    format!("DPI do dispositivo definido em {dpi}")
}

/// Troca `& < > " '` e remove tabs/quebras (o protocolo com o PowerShell é uma linha por aviso).
pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\r' | '\n' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Argumento de `powershell -EncodedCommand`: base64 do UTF-16LE.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn encoded_command(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    base64(&bytes)
}

#[cfg(windows)]
fn script() -> String {
    format!(
        r#"$ErrorActionPreference = 'SilentlyContinue'
[Console]::InputEncoding = [Text.Encoding]::UTF8
$id = '{APP_ID}'
$k = "HKCU:\Software\Classes\AppUserModelId\$id"
if (-not (Test-Path $k)) {{ New-Item $k -Force | Out-Null }}
New-ItemProperty $k -Name DisplayName -Value '{APP_NAME}' -PropertyType String -Force | Out-Null
New-ItemProperty $k -Name ShowInSettings -Value 1 -PropertyType DWord -Force | Out-Null
[void][Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]
[void][Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime]
$notifier = [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($id)
while ($null -ne ($line = [Console]::In.ReadLine())) {{
  $p = $line.Split("`t")
  if ($p.Count -lt 2) {{ continue }}
  $xml = New-Object Windows.Data.Xml.Dom.XmlDocument
  $xml.LoadXml('<toast><visual><binding template="ToastGeneric"><text>' + $p[0] + '</text><text>' + $p[1] + '</text></binding></visual></toast>')
  $toast = New-Object Windows.UI.Notifications.ToastNotification $xml
  $toast.Tag = 'dpi'
  $toast.Group = 'g7xx'
  $notifier.Show($toast)
}}"#
    )
}

/// Registra o nome "Logi Hub" para os avisos (HKCU\Software\Classes\AppUserModelId\LogiHub).
#[cfg(windows)]
fn register_app_id() {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    if let Ok((key, _)) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(format!(r"Software\Classes\AppUserModelId\{APP_ID}")) {
        let _ = key.set_value("DisplayName", &APP_NAME);
        let _ = key.set_value("ShowInSettings", &1u32);
    }
}

/// Mostra um aviso pela API nativa do Windows.
#[cfg(windows)]
fn show_native(title: &str, body: &str) -> windows::core::Result<()> {
    use windows::core::HSTRING;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

    // Já inicializado em outro modo nesta thread não é problema: o WinRT segue funcionando.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual></toast>"#,
        xml_escape(title),
        xml_escape(body)
    )))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    toast.SetTag(&HSTRING::from("dpi"))?;
    toast.SetGroup(&HSTRING::from("g7xx"))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)
}

pub struct Notifier {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    /// `None`: ainda não tentou a API nativa; `Some(false)`: falhou (usa o PowerShell); `Some(true)`: funciona.
    native: Option<bool>,
}

impl Notifier {
    pub fn new() -> Self {
        Notifier { child: None, stdin: None, native: None }
    }

    #[cfg(windows)]
    fn start(&mut self) -> bool {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        let spawned = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-EncodedCommand"])
            .arg(encoded_command(&script()))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn();
        match spawned {
            Ok(mut child) => {
                self.stdin = child.stdin.take();
                self.child = Some(child);
                self.stdin.is_some()
            }
            Err(_) => false,
        }
    }

    #[cfg(not(windows))]
    fn start(&mut self) -> bool {
        false
    }

    /// Mostra um aviso. Tenta a API nativa; se ela falhar, usa o PowerShell (e o reinicia uma vez se morrer).
    pub fn show(&mut self, title: &str, body: &str) {
        #[cfg(windows)]
        if self.native != Some(false) {
            if self.native.is_none() {
                register_app_id();
            }
            match show_native(title, body) {
                Ok(()) => {
                    self.native = Some(true);
                    return;
                }
                Err(_) => self.native = Some(false),
            }
        }
        let line = format!("{}\t{}\n", xml_escape(title), xml_escape(body));
        for _ in 0..2 {
            if self.stdin.is_none() && !self.start() {
                break;
            }
            if let Some(w) = self.stdin.as_mut() {
                if w.write_all(line.as_bytes()).and_then(|_| w.flush()).is_ok() {
                    return;
                }
            }
            self.stdin = None;
            if let Some(mut c) = self.child.take() {
                let _ = c.kill();
            }
        }
        crate::errln!("[aviso] {title}: {body}");
    }

    /// Fecha a entrada e espera o PowerShell terminar de mostrar (uso em comandos de uma vez só).
    pub fn finish(mut self) {
        if self.native == Some(true) {
            // Dá um instante para o Windows exibir o aviso antes de o processo (de uma vez só) terminar.
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        self.stdin = None;
        if let Some(mut c) = self.child.take() {
            let _ = c.wait();
        }
    }
}

impl Drop for Notifier {
    fn drop(&mut self) {
        self.stdin = None;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_vectors() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b""), "");
    }

    #[test]
    fn encoded_command_is_utf16le() {
        assert_eq!(encoded_command("A"), "QQA=");
    }

    #[test]
    fn escapes_xml_and_separators() {
        assert_eq!(xml_escape("a<b>&\"x\"\t\n"), "a&lt;b&gt;&amp;&quot;x&quot;  ");
    }

    #[test]
    fn dpi_message_matches_ghub_wording() {
        assert_eq!(dpi_text(20000), "DPI do dispositivo definido em 20000");
    }
}
