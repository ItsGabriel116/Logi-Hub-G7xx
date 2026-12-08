//! Avisos do Windows (toast) como os do G HUB: "DPI do dispositivo definido em 20000".
//!
//! Sem dependências extras: um PowerShell 5.1 fica aberto lendo linhas `título<TAB>texto`
//! da entrada padrão e mostra cada uma como toast. O app aparece como "Logitech Hub G7xx"
//! (o nome é registrado em HKCU\Software\Classes\AppUserModelId). Fora do Windows o aviso
//! só é escrito no terminal.

use std::io::Write;
use std::process::{Child, ChildStdin};

#[cfg_attr(not(windows), allow(dead_code))]
pub const APP_NAME: &str = "Logitech Hub G7xx";
#[cfg(windows)]
const APP_ID: &str = "LogitechHubG7xx";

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

pub struct Notifier {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
}

impl Notifier {
    pub fn new() -> Self {
        Notifier { child: None, stdin: None }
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

    /// Mostra um aviso. Se o PowerShell morreu, reinicia uma vez.
    pub fn show(&mut self, title: &str, body: &str) {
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
        eprintln!("[aviso] {title}: {body}");
    }

    /// Fecha a entrada e espera o PowerShell terminar de mostrar (uso em comandos de uma vez só).
    pub fn finish(mut self) {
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
