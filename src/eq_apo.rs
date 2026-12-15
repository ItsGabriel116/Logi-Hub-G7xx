//! EQ do headset via Equalizer APO. Só usa a biblioteca padrão.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const BANDS_HZ: [u32; 10] = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
pub const DEVICE: &str = "G733";
const EQ_FILE: &str = "logihub-eq.txt";
const MAIN_FILE: &str = "config.txt";
const DOWNLOAD_URL: &str = "https://sourceforge.net/projects/equalizerapo/";
const Q: f64 = 1.41; // uma oitava por banda

#[derive(Debug)]
pub enum Status {
    /// Instalado; contém a pasta `config`.
    Ready(PathBuf),
    NotInstalled,
}

fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

#[cfg(windows)]
fn registry(value: &str) -> Option<PathBuf> {
    use winreg::{enums::HKEY_LOCAL_MACHINE, RegKey};
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\EqualizerAPO").ok()?;
    key.get_value::<String, _>(value).ok().map(PathBuf::from)
}

#[cfg(not(windows))]
fn registry(_: &str) -> Option<PathBuf> {
    None
}

pub fn detect() -> Status {
    let dir = registry("ConfigPath")
        .or_else(|| registry("InstallPath").map(|p| p.join("config")));
    match dir {
        Some(d) if d.is_dir() => Status::Ready(d),
        _ => Status::NotInstalled,
    }
}

/// Abre a página oficial de download no navegador.
pub fn open_download_page() -> io::Result<()> {
    command("cmd").args(["/C", "start", "", DOWNLOAD_URL]).spawn().map(|_| ())
}

/// Abre o seletor de dispositivos (para marcar o G733 depois de instalado).
pub fn open_device_selector() -> io::Result<()> {
    let dir = registry("InstallPath")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Equalizer APO não instalado"))?;
    let exe = ["DeviceSelector.exe", "Configurator.exe"]
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.exists())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "seletor não encontrado"))?;
    // "start" permite o pedido de elevação (UAC).
    // As ferramentas do APO são Qt: precisam rodar a partir da própria pasta e sem
    // variáveis QT_* deixadas por outros programas, senão não acham o plugin de janela.
    command("cmd")
        .args(["/C", "start", ""])
        .arg(exe)
        .current_dir(&dir)
        .env_remove("QT_PLUGIN_PATH")
        .env_remove("QT_QPA_PLATFORM_PLUGIN_PATH")
        .spawn()
        .map(|_| ())
}

/// Ganho (dB) de um filtro de pico (RBJ) na frequência `f`, a 48 kHz.
fn peak_db(f: f64, f0: f64, gain: f64) -> f64 {
    let fs = 48_000.0;
    let a = 10f64.powf(gain / 40.0);
    let w0 = 2.0 * std::f64::consts::PI * f0 / fs;
    let alpha = w0.sin() / (2.0 * Q);
    let w = 2.0 * std::f64::consts::PI * f / fs;
    let mag = |b0: f64, b1: f64, b2: f64| {
        let re = b0 + b1 * w.cos() + b2 * (2.0 * w).cos();
        let im = b1 * w.sin() + b2 * (2.0 * w).sin();
        re * re + im * im
    };
    let num = mag(1.0 + alpha * a, -2.0 * w0.cos(), 1.0 - alpha * a);
    let den = mag(1.0 + alpha / a, -2.0 * w0.cos(), 1.0 - alpha / a);
    10.0 * (num / den).log10()
}

/// Atenuação necessária para a curva somada não passar de 0 dB.
fn preamp(gains: &[f64; 10]) -> f64 {
    let peak = (0..=480)
        .map(|i| 20.0 * 1000f64.powf(i as f64 / 480.0))
        .map(|f| {
            BANDS_HZ
                .iter()
                .zip(gains)
                .map(|(&f0, &g)| peak_db(f, f0 as f64, g))
                .sum::<f64>()
        })
        .fold(0.0, f64::max);
    -(peak * 10.0).ceil() / 10.0
}

pub fn render(gains: &[f64; 10]) -> String {
    let gains = gains.map(|g| if g.is_finite() { g.clamp(-12.0, 12.0) } else { 0.0 });
    let mut s = format!(
        "# Gerado pelo Logi Hub. Não edite.\r\nDevice: {DEVICE}\r\nPreamp: {:.1} dB\r\n",
        preamp(&gains) + 0.0
    );
    for (i, (f, g)) in BANDS_HZ.iter().zip(gains).enumerate() {
        s += &format!("Filter {}: ON PK Fc {f} Hz Gain {g:.1} dB Q {Q}\r\n", i + 1);
    }
    s + "Device: all\r\n"
}

/// Acrescenta o `Include` uma única vez, preservando o resto do config.txt.
fn ensure_include(dir: &Path) -> io::Result<()> {
    let path = dir.join(MAIN_FILE);
    let mut content = match fs::read(&path) {
        Ok(c) => c,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let line = format!("Include: {EQ_FILE}");
    if String::from_utf8_lossy(&content).lines().any(|l| l.trim().eq_ignore_ascii_case(&line)) {
        return Ok(());
    }
    let backup = dir.join("config.txt.logihub.bak");
    if !content.is_empty() && !backup.exists() {
        fs::write(backup, &content)?;
    }
    if !content.is_empty() && !content.ends_with(b"\n") {
        content.extend_from_slice(b"\r\n");
    }
    content.extend_from_slice(format!("Device: all\r\n{line}\r\n").as_bytes());
    fs::write(path, content)
}

/// Aplica as 10 bandas (dB). O Equalizer APO recarrega sozinho.
pub fn apply(dir: &Path, gains: &[f64; 10]) -> io::Result<()> {
    fs::write(dir.join(EQ_FILE), render(gains))?;
    ensure_include(dir)
}

/// Ganhos gravados no nosso arquivo (zeros se ainda não existir ou estiver desligado).
pub fn read_gains(dir: &Path) -> [i32; 10] {
    let mut gains = [0; 10];
    let text = fs::read_to_string(dir.join(EQ_FILE)).unwrap_or_default();
    let values = text.lines().filter(|l| l.starts_with("Filter ")).filter_map(|l| {
        let v = l.split_once("Gain ")?.1.split_once(" dB")?.0;
        v.parse::<f64>().ok()
    });
    for (slot, v) in gains.iter_mut().zip(values) {
        *slot = v.round() as i32;
    }
    gains
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_has_no_attenuation() {
        assert!(render(&[0.0; 10]).contains("Preamp: 0.0 dB"));
    }

    #[test]
    fn boost_is_compensated() {
        assert!(preamp(&[6.0; 10]) <= -6.0);
        assert_eq!(preamp(&[-6.0; 10]), 0.0);
    }

    #[test]
    fn include_added_once_and_content_kept() {
        let d = std::env::temp_dir().join(format!("eqapo-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join(MAIN_FILE), "Preamp: -3 dB").unwrap();
        apply(&d, &[1.0; 10]).unwrap();
        apply(&d, &[2.0; 10]).unwrap();
        assert_eq!(read_gains(&d), [2; 10]);
        let c = fs::read_to_string(d.join(MAIN_FILE)).unwrap();
        assert!(c.starts_with("Preamp: -3 dB\r\n"));
        assert_eq!(c.matches("Include: logihub-eq.txt").count(), 1);
        fs::remove_dir_all(d).unwrap();
    }
}
