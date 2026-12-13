//! Mouse Logitech G703 (e G703 LIGHTSPEED/HERO) sobre HID++ 2.0, sem o G HUB.
//!
//! Os números das features e o formato dos perfis vêm do projeto Lghub (HolyJoey/Lghub,
//! `mouse.py` e `osd.py`), que por sua vez segue o G HUB: DPI (0x2201), taxa de relatório
//! (0x8060), perfis na memória do mouse (0x8100) e bateria (0x1000/0x1001/0x1004).
//!
//! O mouse aparece de duas formas: pelo cabo (046d:c087 / c090, endereço 0xFF) ou pelo
//! receptor LIGHTSPEED (endereço 1-6, o mouse é achado pelo nome "G703").

use std::time::Duration;

use crate::hidpp::{self, Device, Error, Event, Payload, Result};

pub const VENDOR_ID: u16 = 0x046D;
/// Página vendor HID++ dos mouses e receptores Logitech.
pub const USAGE_PAGE: u16 = 0xFF00;
/// Coleção do relatório longo (0x11, 20 bytes).
pub const LONG_USAGE: u16 = 0x0002;
pub const WIRED_INDEX: u8 = 0xFF;

pub struct Model {
    pub name: &'static str,
    /// PID quando está no cabo USB.
    pub wired: u16,
}

pub const MODELS: [Model; 2] = [
    Model { name: "G703", wired: 0xC087 },
    Model { name: "G703 LIGHTSPEED", wired: 0xC090 },
];

/// Receptores LIGHTSPEED conhecidos (lista do Lghub).
pub const RECEIVERS: [u16; 10] = [0xC539, 0xC53A, 0xC53F, 0xC541, 0xC545, 0xC547, 0xC53D, 0xC543, 0xC54D, 0xC54F];

pub const FEAT_NAME: u16 = 0x0005;
pub const FEAT_BATTERY_STATUS: u16 = 0x1000;
pub const FEAT_BATTERY_VOLTAGE: u16 = 0x1001;
pub const FEAT_UNIFIED_BATTERY: u16 = 0x1004;
pub const FEAT_DPI: u16 = 0x2201;
pub const FEAT_REPORT_RATE: u16 = 0x8060;
pub const FEAT_ONBOARD: u16 = 0x8100;

pub fn feature_name(id: u16) -> &'static str {
    match id {
        0x0000 => "Root",
        0x0001 => "FeatureSet",
        0x0003 => "Versão de firmware",
        FEAT_NAME => "Nome do dispositivo",
        FEAT_BATTERY_STATUS => "Bateria (nível)",
        FEAT_BATTERY_VOLTAGE => "Bateria (tensão)",
        FEAT_UNIFIED_BATTERY => "Bateria (unificada)",
        FEAT_DPI => "DPI ajustável",
        0x2202 => "DPI ajustável (estendido)",
        FEAT_REPORT_RATE => "Taxa de relatório",
        FEAT_ONBOARD => "Perfis na memória do mouse",
        0x8110 => "Teclas do mouse (spy)",
        0x8070 | 0x8071 => "Iluminação",
        _ => "",
    }
}

// --- DPI ----------------------------------------------------------------------------

/// Valores de DPI que o sensor aceita: uma lista explícita ou uma faixa com passo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DpiRange {
    pub values: Vec<u16>,
    pub low: u16,
    pub high: u16,
    pub step: u16,
}

impl Default for DpiRange {
    fn default() -> Self {
        DpiRange { values: Vec::new(), low: 100, high: 25600, step: 50 }
    }
}

impl DpiRange {
    /// O valor aceito mais próximo de `dpi`.
    pub fn clamp(&self, dpi: u32) -> u16 {
        if !self.values.is_empty() {
            return *self.values.iter().min_by_key(|v| (i64::from(**v) - i64::from(dpi)).abs()).unwrap();
        }
        let dpi = dpi.clamp(u32::from(self.low), u32::from(self.high));
        let step = u32::from(self.step.max(1));
        let low = u32::from(self.low);
        let snapped = low + ((dpi - low) + step / 2) / step * step;
        snapped.min(u32::from(self.high)) as u16
    }
}

/// 0x2201 lista valores de DPI; uma palavra 0xE0nn significa "de nn em nn, do valor
/// anterior até o próximo" (mesma regra do Lghub).
pub fn parse_dpi_list(words: &[u16]) -> DpiRange {
    let mut values: Vec<u16> = Vec::new();
    let mut ranges: Vec<(u16, u16, u16)> = Vec::new();
    for (i, &w) in words.iter().enumerate() {
        if w == 0 {
            break;
        }
        if w >> 13 == 0b111 {
            if i + 1 < words.len() {
                if let Some(prev) = values.pop() {
                    ranges.push((prev, words[i + 1], w & 0x1FFF));
                }
            }
            continue;
        }
        if let Some(last) = ranges.last() {
            if w == last.1 {
                continue;
            }
        }
        values.push(w);
    }
    if let Some(&(low, high, step)) = ranges.first() {
        return DpiRange { values: Vec::new(), low, high, step: step.max(1) };
    }
    if !values.is_empty() {
        values.sort_unstable();
        let (low, high) = (values[0], *values.last().unwrap());
        return DpiRange { values, low, high, step: 1 };
    }
    DpiRange::default()
}

// --- bateria ------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: Option<u8>,
    pub millivolts: Option<u16>,
    pub charging: bool,
    pub state: &'static str,
}

impl Battery {
    pub fn text(&self) -> String {
        let level = match (self.percent, self.millivolts) {
            (Some(p), _) => format!("{p}%"),
            (None, Some(mv)) => format!("{:.2} V", f64::from(mv) / 1000.0),
            _ => "?".into(),
        };
        format!("{level} ({})", self.state)
    }
}

/// Estado de carga em 0x1000 / 0x1004 (tabela do Lghub).
fn charge_state(code: u8) -> (&'static str, bool) {
    match code {
        0 => ("descarregando", false),
        1 => ("carregando", true),
        2 => ("quase cheia", true),
        3 => ("carregada", true),
        4 => ("carregando devagar", true),
        _ => ("descarregando", false),
    }
}

// --- perfis na memória (0x8100) -----------------------------------------------------

const ROM_SECTOR: u16 = 0x0100;
const CHUNK: usize = 16;
const P_DEFAULT_DPI: usize = 1;
const P_DPI: usize = 3;
pub const DPI_SLOTS: usize = 5;

pub fn crc_ccitt(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

fn crc_ok(sector: &[u8]) -> bool {
    sector.len() > 2 && u16::from_be_bytes([sector[sector.len() - 2], sector[sector.len() - 1]]) == crc_ccitt(&sector[..sector.len() - 2])
}

/// O setor do perfil `number` (1 = primeiro): pelo diretório (setor 0) quando válido; senão
/// o mouse roda os perfis de fábrica (ROM | n).
pub fn profile_sector(directory: &[u8], number: u8) -> u16 {
    if number == 0 {
        return ROM_SECTOR | 1;
    }
    if crc_ok(directory) {
        let mut found = 0u8;
        let mut i = 0;
        while i + 4 <= directory.len().saturating_sub(2) {
            let sector = u16::from_be_bytes([directory[i], directory[i + 1]]);
            if sector == 0xFFFF {
                break;
            }
            found += 1;
            if found == number {
                return sector;
            }
            i += 4;
        }
    }
    ROM_SECTOR | u16::from(number)
}

/// Os cinco níveis de DPI de um perfil (0 = não usado).
pub fn profile_dpi_levels(sector: &[u8]) -> [u16; DPI_SLOTS] {
    let mut out = [0u16; DPI_SLOTS];
    for (i, level) in out.iter_mut().enumerate() {
        let at = P_DPI + 2 * i;
        if sector.len() >= at + 2 {
            let v = u16::from_le_bytes([sector[at], sector[at + 1]]);
            *level = if v == 0xFFFF { 0 } else { v };
        }
    }
    out
}

/// Níveis de DPI do perfil ativo e qual deles está em uso.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Onboard {
    pub profile: u8,
    pub slot: usize,
    pub levels: [u16; DPI_SLOTS],
    pub default_slot: usize,
}

impl Onboard {
    pub fn current_dpi(&self) -> Option<u16> {
        self.levels.get(self.slot).copied().filter(|d| *d != 0)
    }
}

// --- o mouse ------------------------------------------------------------------------

pub struct Mouse {
    pub dev: Device,
    pub name: String,
    pub pid: u16,
    /// `true` se está ligado pelo receptor (endereço 1-6) e não pelo cabo.
    pub via_receiver: bool,
    /// Libera gravar na memória do mouse pelo receptor (`--allow-wireless`). Não recomendado.
    pub allow_wireless: bool,
}

impl Mouse {
    /// Monta um `Mouse` sobre um `Device` já aberto (testes e `open`).
    pub fn from_device(dev: Device, name: String, pid: u16, via_receiver: bool) -> Self {
        Mouse { dev, name, pid, via_receiver, allow_wireless: false }
    }

    /// Procura um G703: primeiro pelo cabo, depois nos receptores LIGHTSPEED.
    pub fn open() -> Result<Self> {
        let mut last_err = Error::NotFound;
        for m in MODELS.iter() {
            match hidpp::open_with(VENDOR_ID, m.wired, USAGE_PAGE, LONG_USAGE, WIRED_INDEX) {
                Ok(dev) => {
                    if dev.ping().is_ok() {
                        let name = read_name(&dev).unwrap_or_else(|_| m.name.to_string());
                        return Ok(Mouse::from_device(dev, name, m.wired, false));
                    }
                }
                Err(Error::NotFound) => {}
                Err(e) => last_err = e,
            }
        }
        for pid in RECEIVERS {
            match hidpp::open_with(VENDOR_ID, pid, USAGE_PAGE, LONG_USAGE, 1) {
                Ok(mut dev) => match find_in_receiver(&mut dev) {
                    Some(name) => return Ok(Mouse::from_device(dev, name, pid, true)),
                    None => last_err = Error::msg("receptor encontrado, mas o G703 não respondeu (mouse ligado?)"),
                },
                Err(Error::NotFound) => {}
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    pub(crate) fn call(&self, id: u16, func: u8, params: &[u8]) -> Result<Payload> {
        let f = self.dev.feature(id)?;
        self.dev.request(f.index, func, params)
    }

    pub fn has(&self, id: u16) -> bool {
        self.dev.feature(id).is_ok()
    }

    pub fn connection_text(&self) -> String {
        if self.via_receiver {
            format!("receptor LIGHTSPEED (slot {})", self.dev.device_index())
        } else {
            "cabo USB".into()
        }
    }

    pub fn features(&self) -> (Vec<hidpp::Feature>, Option<Error>) {
        self.dev.list_features()
    }

    // --- DPI (0x2201) ----------------------------------------------------------------

    pub fn dpi_range(&self) -> Result<DpiRange> {
        let r = self.call(FEAT_DPI, 1, &[0])?;
        let words: Vec<u16> = (0..7).map(|i| u16::from_be_bytes([r[1 + 2 * i], r[2 + 2 * i]])).collect();
        Ok(parse_dpi_list(&words))
    }

    /// DPI atual do sensor.
    pub fn dpi(&self) -> Result<u16> {
        let r = self.call(FEAT_DPI, 2, &[0])?;
        Ok(u16::from_be_bytes([r[1], r[2]]))
    }

    /// Define o DPI ao vivo e devolve o valor realmente aplicado (ajustado à faixa do sensor).
    pub fn set_dpi(&self, dpi: u32) -> Result<u16> {
        let value = self.dpi_range().unwrap_or_default().clamp(dpi);
        self.call(FEAT_DPI, 3, &[0, (value >> 8) as u8, value as u8])?;
        Ok(value)
    }

    // --- taxa de relatório (0x8060) ----------------------------------------------------

    /// Taxas aceitas em Hz, da maior para a menor.
    pub fn report_rates(&self) -> Result<Vec<u32>> {
        let mask = self.call(FEAT_REPORT_RATE, 0, &[])?[0];
        let mut rates: Vec<u32> = (0..8).filter(|bit| mask >> bit & 1 == 1).map(|bit| 1000 / (bit + 1)).collect();
        rates.sort_unstable_by(|a, b| b.cmp(a));
        Ok(rates)
    }

    pub fn report_rate(&self) -> Result<u32> {
        let ms = u32::from(self.call(FEAT_REPORT_RATE, 1, &[])?[0]);
        Ok(1000u32.checked_div(ms).unwrap_or(0))
    }

    pub fn set_report_rate(&self, hz: u32) -> Result<()> {
        if hz == 0 || 1000 % hz != 0 || !self.report_rates()?.contains(&hz) {
            return Err(Error::msg(format!("taxa de {hz} Hz não suportada")));
        }
        self.call(FEAT_REPORT_RATE, 2, &[(1000 / hz) as u8]).map(|_| ())
    }

    // --- bateria -----------------------------------------------------------------------

    pub fn battery(&self) -> Result<Battery> {
        if self.has(FEAT_UNIFIED_BATTERY) {
            let r = self.call(FEAT_UNIFIED_BATTERY, 1, &[])?;
            let (state, charging) = charge_state(r[2]);
            return Ok(Battery { percent: Some(r[0].min(100)), millivolts: None, charging, state });
        }
        if self.has(FEAT_BATTERY_STATUS) {
            let r = self.call(FEAT_BATTERY_STATUS, 0, &[])?;
            let (state, charging) = charge_state(r[2]);
            return Ok(Battery { percent: Some(r[0].min(100)), millivolts: None, charging, state });
        }
        if self.has(FEAT_BATTERY_VOLTAGE) {
            let r = self.call(FEAT_BATTERY_VOLTAGE, 0, &[])?;
            let charging = r[2] & 0x80 != 0;
            let state = if charging { "carregando" } else { "descarregando" };
            return Ok(Battery { percent: None, millivolts: Some(u16::from_be_bytes([r[0], r[1]])), charging, state });
        }
        Err(Error::Unsupported("bateria".into()))
    }

    // --- perfis na memória (0x8100), só leitura ---------------------------------------

    /// Descrição da memória de perfis (0x8100 fn 0).
    pub fn description(&self) -> Result<Description> {
        let r = self.call(FEAT_ONBOARD, 0, &[])?;
        let size = usize::from(u16::from_be_bytes([r[7], r[8]]));
        if !(CHUNK..=1024).contains(&size) {
            return Err(Error::msg(format!("tamanho de setor inesperado: {size}")));
        }
        Ok(Description {
            format: r[1],
            profiles: usize::from(r[3]),
            rom_profiles: usize::from(r[4]),
            buttons: usize::from(r[5]),
            sector_size: size,
        })
    }

    /// Tamanho de um setor de perfil.
    fn sector_size(&self) -> Result<usize> {
        Ok(self.description()?.sector_size)
    }

    fn read_sector(&self, sector: u16, size: usize) -> Result<Vec<u8>> {
        let mut out = vec![0u8; size];
        let mut offset = 0;
        while offset < size {
            let at = offset.min(size - CHUNK); // o mouse não lê além do fim
            let at16 = at as u16;
            let chunk = self.call(
                FEAT_ONBOARD,
                5,
                &[(sector >> 8) as u8, sector as u8, (at16 >> 8) as u8, at16 as u8],
            )?;
            out[at..at + CHUNK].copy_from_slice(&chunk[..CHUNK]);
            offset = at + CHUNK;
        }
        Ok(out)
    }

    /// Perfil ativo, nível de DPI em uso e os cinco níveis do perfil. Só lê.
    pub fn onboard(&self) -> Result<Onboard> {
        let size = self.sector_size()?;
        let profile = self.call(FEAT_ONBOARD, 4, &[])?[1];
        let slot = usize::from(self.call(FEAT_ONBOARD, 11, &[])?[0]);
        let directory = self.read_sector(0, size)?;
        let data = self.read_sector(profile_sector(&directory, profile), size)?;
        let default_slot = usize::from(data[P_DEFAULT_DPI]);
        Ok(Onboard {
            profile,
            slot,
            levels: profile_dpi_levels(&data),
            default_slot: if default_slot < DPI_SLOTS { default_slot } else { 0 },
        })
    }

    // --- eventos -----------------------------------------------------------------------

    /// O DPI novo que uma notificação do mouse indica, ou `None` se ela não é de DPI.
    ///
    /// - 0x8100 evento 1: o botão de DPI mudou o nível; o DPI vem do perfil (como o G HUB).
    /// - 0x2201 evento 0: o próprio mouse informa `[sensor, DPI]`.
    pub fn dpi_from_event(&self, ev: &Event) -> Option<u16> {
        let index_of = |id| self.dev.feature(id).ok().map(|f| f.index);
        if Some(ev.feature_index) == index_of(FEAT_ONBOARD) && ev.event == 1 {
            return self.onboard().ok().and_then(|o| o.current_dpi()).or_else(|| self.dpi().ok());
        }
        if Some(ev.feature_index) == index_of(FEAT_DPI) && ev.event == 0 {
            let dpi = u16::from_be_bytes([ev.params[1], ev.params[2]]);
            return if dpi != 0 { Some(dpi) } else { self.dpi().ok() };
        }
        None
    }
}

// --- edição de perfis ---------------------------------------------------------------

/// Parâmetros da memória de perfis do mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Description {
    /// Formato do perfil (byte 1). O layout de `Profile` só vale para o formato 3.
    pub format: u8,
    pub profiles: usize,
    pub rom_profiles: usize,
    pub buttons: usize,
    pub sector_size: usize,
}

pub const KNOWN_FORMAT: u8 = 3;
const P_BUTTONS: usize = 32;
const P_SHIFTED_BUTTONS: usize = 96;
pub const BUTTON_SLOTS: usize = 16;

/// Confere se um setor de perfil lido do mouse tem o layout que este programa conhece.
/// Gravar com o layout errado corrompe botões e LEDs, então qualquer dúvida recusa.
pub fn check_layout(format: u8, data: &[u8], range: &DpiRange) -> std::result::Result<(), String> {
    if format != KNOWN_FORMAT {
        return Err(format!("formato de perfil {format} (só o formato {KNOWN_FORMAT} é conhecido)"));
    }
    if data.len() < P_LEDS + LED_SIZE * LED_SLOTS + 2 {
        return Err(format!("setor de {} bytes é pequeno demais", data.len()));
    }
    if !crc_ok(data) {
        return Err("o CRC do perfil lido não confere".into());
    }
    if !(data[0] == 0xFF || (1..=8).contains(&data[0])) {
        return Err(format!("taxa de relatório inválida no perfil ({})", data[0]));
    }
    for (name, at) in [("DPI padrão", P_DEFAULT_DPI), ("DPI shift", P_SHIFT_DPI)] {
        if usize::from(data[at]) >= DPI_SLOTS {
            return Err(format!("{name} aponta para o nível {}", data[at]));
        }
    }
    for (i, level) in profile_dpi_levels(data).iter().enumerate() {
        let raw = u16::from_le_bytes([data[P_DPI + 2 * i], data[P_DPI + 2 * i + 1]]);
        let ok = *level == 0 || raw == 0xFFFF || if range.values.is_empty() { (range.low..=range.high).contains(level) } else { range.values.contains(level) };
        if !ok {
            return Err(format!("nível de DPI {} fora da faixa do sensor ({level})", i + 1));
        }
    }
    for (base, label) in [(P_BUTTONS, "botão"), (P_SHIFTED_BUTTONS, "botão G-Shift")] {
        for i in 0..BUTTON_SLOTS {
            let kind = data[base + 4 * i];
            if !matches!(kind, 0x00 | 0x80 | 0x90 | 0xFF) {
                return Err(format!("{label} {} com ação desconhecida (0x{kind:02x})", i + 1));
            }
        }
    }
    Ok(())
}

fn lock_path() -> std::path::PathBuf {
    crate::voice::config_dir().join("mouse-write.lock")
}

/// `true` enquanto outro processo grava na memória do mouse (o monitor de DPI espera).
pub fn write_in_progress() -> bool {
    std::fs::metadata(lock_path())
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map_or(false, |age| age < Duration::from_secs(120))
}

struct WriteLock;

impl WriteLock {
    fn take() -> WriteLock {
        let path = lock_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, b"1");
        WriteLock
    }
}

impl Drop for WriteLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(lock_path());
    }
}

const P_SHIFT_DPI: usize = 2;
const P_LEDS: usize = 208;
pub const LED_SIZE: usize = 11;
pub const LED_SLOTS: usize = 2;
const DIRECTORY: u16 = 0x0000;

pub const LED_OFF: u8 = 0x00;
pub const LED_FIXED: u8 = 0x01;
pub const LED_CYCLE: u8 = 0x03;
pub const LED_BREATHING: u8 = 0x0A;

/// Nomes das duas zonas de LED do G703 (`primary`, `branding` no Lghub).
pub const LED_ZONES: [&str; LED_SLOTS] = ["principal", "logo"];

/// Efeito de uma zona de LED: 11 bytes no perfil (formato do Lghub / G HUB).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Led {
    pub raw: [u8; LED_SIZE],
}

impl Led {
    pub fn effect(&self) -> u8 {
        self.raw[0]
    }

    pub fn effect_name(&self) -> &'static str {
        match self.effect() {
            LED_OFF => "desligado",
            LED_FIXED => "fixo",
            LED_BREATHING => "respirar",
            LED_CYCLE => "ciclo",
            _ => "outro",
        }
    }

    pub fn color(&self) -> (u8, u8, u8) {
        match self.effect() {
            LED_FIXED | LED_BREATHING => (self.raw[1], self.raw[2], self.raw[3]),
            _ => (0x2F, 0x8C, 0xFF),
        }
    }

    /// Milissegundos por ciclo / respiração.
    pub fn period(&self) -> u16 {
        let (hi, lo) = match self.effect() {
            LED_CYCLE => (6, 7),
            LED_BREATHING => (4, 5),
            _ => return 3000,
        };
        let v = u16::from_be_bytes([self.raw[hi], self.raw[lo]]);
        if v != 0 { v } else if self.effect() == LED_CYCLE { 10000 } else { 3000 }
    }

    /// 1-100 %. O aparelho guarda 0 para "cheio".
    pub fn brightness(&self) -> u8 {
        let at = match self.effect() {
            LED_CYCLE => 8,
            LED_BREATHING => 7,
            _ => return 100,
        };
        let v = self.raw[at];
        if (1..=100).contains(&v) { v } else { 100 }
    }

    pub fn off() -> Led {
        Led { raw: [0; LED_SIZE] }
    }

    pub fn build(effect: u8, color: (u8, u8, u8), period_ms: u32, brightness: u32) -> Led {
        let period = period_ms.clamp(1000, 20000) as u16;
        let bright = brightness.clamp(1, 100) as u8;
        let mut raw = [0u8; LED_SIZE];
        let p = period.to_be_bytes();
        match effect {
            LED_FIXED => raw[..5].copy_from_slice(&[LED_FIXED, color.0, color.1, color.2, 0]),
            LED_BREATHING => {
                raw[..8].copy_from_slice(&[LED_BREATHING, color.0, color.1, color.2, p[0], p[1], 0, bright])
            }
            LED_CYCLE => raw[..9].copy_from_slice(&[LED_CYCLE, 0, 0, 0, 0, 0, p[0], p[1], bright]),
            _ => {}
        }
        Led { raw }
    }
}

/// Um perfil na memória do mouse. As edições mudam `data`; `original` é o que o mouse guarda.
#[derive(Clone, Debug)]
pub struct Profile {
    pub number: u8,
    pub sector: u16,
    pub enabled: bool,
    pub data: Vec<u8>,
    original: Vec<u8>,
}

impl Profile {
    pub fn dirty(&self) -> bool {
        self.data != self.original
    }

    pub fn levels(&self) -> [u16; DPI_SLOTS] {
        profile_dpi_levels(&self.data)
    }

    pub fn set_dpi(&mut self, slot: usize, value: u16) {
        self.data[P_DPI + 2 * slot..P_DPI + 2 * slot + 2].copy_from_slice(&value.to_le_bytes());
    }

    pub fn default_slot(&self) -> usize {
        let v = usize::from(self.data[P_DEFAULT_DPI]);
        if v < DPI_SLOTS { v } else { 0 }
    }

    pub fn set_default_slot(&mut self, slot: usize) {
        self.data[P_DEFAULT_DPI] = slot as u8;
    }

    pub fn shift_slot(&self) -> usize {
        let v = usize::from(self.data[P_SHIFT_DPI]);
        if v < DPI_SLOTS { v } else { 0 }
    }

    pub fn set_shift_slot(&mut self, slot: usize) {
        self.data[P_SHIFT_DPI] = slot as u8;
    }

    pub fn led(&self, i: usize) -> Led {
        let at = P_LEDS + LED_SIZE * i;
        let mut raw = [0u8; LED_SIZE];
        raw.copy_from_slice(&self.data[at..at + LED_SIZE]);
        Led { raw }
    }

    pub fn set_led(&mut self, i: usize, led: Led) {
        let at = P_LEDS + LED_SIZE * i;
        self.data[at..at + LED_SIZE].copy_from_slice(&led.raw);
    }
}

// --- ações dos botões ---------------------------------------------------------------

/// Ação de um botão: 4 bytes como o mouse guarda (0x80 HID, 0x90 especial, 0x00 macro, FFFFFFFF desligado).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action(pub [u8; 4]);

/// (id usado na linha de comando/UI, texto, bytes)
pub const PRESETS: &[(&str, &str, [u8; 4])] = &[
    ("left", "Clique esquerdo", [0x80, 0x01, 0x00, 0x01]),
    ("right", "Clique direito", [0x80, 0x01, 0x00, 0x02]),
    ("middle", "Clique do meio", [0x80, 0x01, 0x00, 0x04]),
    ("back", "Voltar", [0x80, 0x01, 0x00, 0x08]),
    ("forward", "Avançar", [0x80, 0x01, 0x00, 0x10]),
    ("scroll-left", "Rolar para a esquerda", [0x90, 0x01, 0, 0]),
    ("scroll-right", "Rolar para a direita", [0x90, 0x02, 0, 0]),
    ("dpi-up", "DPI +", [0x90, 0x03, 0, 0]),
    ("dpi-down", "DPI −", [0x90, 0x04, 0, 0]),
    ("dpi-cycle", "Alternar DPI", [0x90, 0x05, 0, 0]),
    ("dpi-default", "DPI padrão", [0x90, 0x06, 0, 0]),
    ("dpi-shift", "DPI shift (segurar)", [0x90, 0x07, 0, 0]),
    ("next-profile", "Próximo perfil", [0x90, 0x08, 0, 0]),
    ("prev-profile", "Perfil anterior", [0x90, 0x09, 0, 0]),
    ("cycle-profiles", "Alternar perfis", [0x90, 0x0a, 0, 0]),
    ("gshift", "G-Shift (segurar)", [0x90, 0x0b, 0, 0]),
    ("vol-up", "Volume +", [0x80, 0x03, 0x00, 0xe9]),
    ("vol-down", "Volume −", [0x80, 0x03, 0x00, 0xea]),
    ("mute", "Mudo", [0x80, 0x03, 0x00, 0xe2]),
    ("play-pause", "Play/Pause", [0x80, 0x03, 0x00, 0xcd]),
    ("media-next", "Próxima faixa", [0x80, 0x03, 0x00, 0xb5]),
    ("media-prev", "Faixa anterior", [0x80, 0x03, 0x00, 0xb6]),
    ("media-stop", "Parar mídia", [0x80, 0x03, 0x00, 0xb7]),
    ("disabled", "Desativado", [0xFF, 0xFF, 0xFF, 0xFF]),
];

const MODIFIERS: &[(&str, u8)] = &[
    ("ctrl", 0x01), ("shift", 0x02), ("alt", 0x04), ("super", 0x08), ("win", 0x08),
    ("rctrl", 0x10), ("rshift", 0x20), ("altgr", 0x40), ("rsuper", 0x80),
];

const NAMED_KEYS: &[(&str, u8)] = &[
    ("enter", 0x28), ("esc", 0x29), ("backspace", 0x2a), ("tab", 0x2b), ("space", 0x2c),
    ("minus", 0x2d), ("equal", 0x2e), ("insert", 0x49), ("home", 0x4a), ("pageup", 0x4b),
    ("delete", 0x4c), ("end", 0x4d), ("pagedown", 0x4e), ("right", 0x4f), ("left", 0x50),
    ("down", 0x51), ("up", 0x52), ("printscreen", 0x46),
];

fn key_usage(name: &str) -> Option<u8> {
    let n = name.to_lowercase();
    if n.len() == 1 {
        let c = n.as_bytes()[0];
        return match c {
            b'a'..=b'z' => Some(0x04 + c - b'a'),
            b'1'..=b'9' => Some(0x1e + c - b'1'),
            b'0' => Some(0x27),
            _ => None,
        };
    }
    if let Some(f) = n.strip_prefix('f').and_then(|d| d.parse::<u8>().ok()) {
        return match f {
            1..=12 => Some(0x3a + f - 1),
            13..=24 => Some(0x68 + f - 13),
            _ => None,
        };
    }
    NAMED_KEYS.iter().find(|(k, _)| *k == n).map(|(_, u)| *u)
}

fn key_name(usage: u8) -> String {
    match usage {
        0x04..=0x1d => ((b'A' + usage - 0x04) as char).to_string(),
        0x1e..=0x26 => ((b'1' + usage - 0x1e) as char).to_string(),
        0x27 => "0".into(),
        0x3a..=0x45 => format!("F{}", usage - 0x3a + 1),
        0x68..=0x73 => format!("F{}", usage - 0x68 + 13),
        _ => NAMED_KEYS
            .iter()
            .find(|(_, u)| *u == usage)
            .map(|(k, _)| {
                let mut c = k.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            })
            .unwrap_or_else(|| format!("tecla 0x{usage:02x}")),
    }
}

impl Action {
    pub const LEFT_CLICK: Action = Action([0x80, 0x01, 0x00, 0x01]);

    pub fn key(modifiers: u8, usage: u8) -> Action {
        Action([0x80, 0x02, modifiers, usage])
    }

    /// Aceita um id de `PRESETS` ou um atalho como `key:ctrl+shift+a`.
    pub fn parse(text: &str) -> std::result::Result<Action, String> {
        let t = text.trim().to_lowercase();
        if let Some((_, _, b)) = PRESETS.iter().find(|(id, _, _)| *id == t) {
            return Ok(Action(*b));
        }
        if let Some(combo) = t.strip_prefix("key:").or_else(|| t.strip_prefix("tecla:")) {
            let mut mods = 0u8;
            let mut usage = None;
            for part in combo.split('+').map(str::trim).filter(|p| !p.is_empty()) {
                if let Some((_, m)) = MODIFIERS.iter().find(|(k, _)| *k == part) {
                    mods |= m;
                } else if usage.is_none() {
                    usage = Some(key_usage(part).ok_or_else(|| format!("tecla desconhecida {part:?}"))?);
                } else {
                    return Err("só uma tecla por atalho (o resto são modificadores: ctrl, shift, alt, super)".into());
                }
            }
            return usage.map(|u| Action::key(mods, u)).ok_or_else(|| "faltou a tecla do atalho".to_string());
        }
        Err(format!("ação desconhecida {text:?}"))
    }

    /// Id textual (inverso de `parse`), `None` para macros e ações que o programa não conhece.
    pub fn id(&self) -> Option<String> {
        if let Some((id, _, _)) = PRESETS.iter().find(|(_, _, b)| *b == self.0) {
            return Some((*id).to_string());
        }
        if self.0[0] == 0x80 && self.0[1] == 0x02 {
            let mut parts: Vec<String> = Vec::new();
            for (k, m) in MODIFIERS.iter().filter(|(k, _)| *k != "win") {
                if self.0[2] & m != 0 {
                    parts.push((*k).to_string());
                }
            }
            parts.push(key_name(self.0[3]).to_lowercase());
            return Some(format!("key:{}", parts.join("+")));
        }
        None
    }

    pub fn describe(&self) -> String {
        if let Some((_, text, _)) = PRESETS.iter().find(|(_, _, b)| *b == self.0) {
            return (*text).to_string();
        }
        match self.0[0] {
            0x80 if self.0[1] == 0x02 => {
                let mut parts: Vec<String> = Vec::new();
                for (k, m) in MODIFIERS.iter().filter(|(k, _)| *k != "win") {
                    if self.0[2] & m != 0 {
                        parts.push((*k).to_string());
                    }
                }
                parts.push(key_name(self.0[3]));
                format!("Tecla {}", parts.join("+"))
            }
            0x80 if self.0[1] == 0x01 => format!("Botão do mouse 0x{:02x}", self.0[3]),
            0x80 => "Mídia".to_string(),
            0x90 => "Função especial".to_string(),
            0x00 => "Macro".to_string(),
            _ => "Desconhecida".to_string(),
        }
    }

    /// Dá para trocar por outra? Macros e ações desconhecidas são preservadas como estão.
    pub fn is_primary_click(&self) -> bool {
        self.0 == Action::LEFT_CLICK.0
    }
}

pub const BUTTON_NAMES: [&str; 5] = ["Botão esquerdo", "Botão direito", "Botão do meio (roda)", "Voltar", "Avançar"];

pub fn button_name(i: usize) -> String {
    BUTTON_NAMES.get(i).map(|s| (*s).to_string()).unwrap_or_else(|| format!("Botão {}", i + 1))
}

impl Profile {
    fn button_at(shifted: bool, i: usize) -> usize {
        (if shifted { P_SHIFTED_BUTTONS } else { P_BUTTONS }) + 4 * i
    }

    pub fn button(&self, i: usize, shifted: bool) -> Action {
        let at = Self::button_at(shifted, i);
        Action([self.data[at], self.data[at + 1], self.data[at + 2], self.data[at + 3]])
    }

    pub fn set_button(&mut self, i: usize, action: Action, shifted: bool) {
        let at = Self::button_at(shifted, i);
        self.data[at..at + 4].copy_from_slice(&action.0);
    }

    /// O mouse precisa manter ao menos um clique esquerdo na camada normal, senão não dá para usá-lo.
    pub fn has_primary_click(&self, buttons: usize) -> bool {
        (0..buttons.min(BUTTON_SLOTS)).any(|i| self.button(i, false).is_primary_click())
    }
}

fn with_crc(data: &[u8]) -> Vec<u8> {
    let mut out = data[..data.len() - 2].to_vec();
    out.extend_from_slice(&crc_ccitt(&out).to_be_bytes());
    out
}

fn backup_dir() -> std::path::PathBuf {
    crate::voice::config_dir().join("backups").join("mouse")
}

impl Mouse {
    pub fn active_profile(&self) -> Result<u8> {
        Ok(self.call(FEAT_ONBOARD, 4, &[])?[1])
    }

    /// Ativa o perfil `number` (o mouse recarrega o que acabou de ser gravado).
    pub fn set_active_profile(&self, number: u8) -> Result<()> {
        self.call(FEAT_ONBOARD, 3, &[0, number]).map(|_| ())
    }

    /// `true` se o mouse roda os perfis da própria memória (modo 1); em modo host (2) um
    /// programa como o G HUB comanda DPI e LED e o perfil gravado só vale depois.
    pub fn is_onboard_mode(&self) -> Result<bool> {
        Ok(self.call(FEAT_ONBOARD, 2, &[])?[0] == 1)
    }

    /// Lê o diretório e todos os perfis. Sem diretório válido o mouse roda os de fábrica
    /// (mostrados aqui; gravar copia para a memória do usuário).
    pub fn load_profiles(&self) -> Result<Vec<Profile>> {
        let desc = self.call(FEAT_ONBOARD, 0, &[])?;
        let (count, rom_count) = (usize::from(desc[3]), usize::from(desc[4]));
        let size = self.sector_size()?;
        let directory = self.read_sector(DIRECTORY, size)?;
        let mut entries: Vec<(u16, bool)> = Vec::new();
        if crc_ok(&directory) {
            let mut i = 0;
            while i + 4 <= directory.len() - 2 {
                let sector = u16::from_be_bytes([directory[i], directory[i + 1]]);
                if sector == 0xFFFF {
                    break;
                }
                entries.push((sector, directory[i + 2] != 0));
                i += 4;
            }
        } else {
            let n = if rom_count != 0 { rom_count } else { count };
            entries = (1..=n as u16).map(|n| (ROM_SECTOR | n, true)).collect();
        }
        entries
            .into_iter()
            .take(count.max(1))
            .enumerate()
            .map(|(i, (sector, enabled))| {
                let data = self.read_sector(sector, size)?;
                Ok(Profile { number: (i + 1) as u8, sector, enabled, original: data.clone(), data })
            })
            .collect()
    }

    fn backup(&self, sector: u16, data: &[u8]) {
        let path = backup_dir().join(format!("sector_{sector:04x}.bin"));
        if !path.exists() {
            let _ = std::fs::create_dir_all(backup_dir());
            let _ = std::fs::write(path, data);
        }
    }

    /// Gravar na flash do mouse só é permitido pelo cabo: o receptor perde pacotes, e um pedaço
    /// perdido ou repetido no meio da gravação deixa o perfil corrompido.
    fn require_cable(&self) -> Result<()> {
        if self.via_receiver && !self.allow_wireless {
            return Err(Error::msg(
                "para gravar na memória do mouse conecte o cabo USB (pelo receptor a gravação pode corromper o perfil e travar o mouse)",
            ));
        }
        Ok(())
    }

    /// Grava um setor (com o CRC no fim) e confere lendo de volta. Se algo falhar no meio,
    /// fecha a sessão de escrita para o mouse não ficar esperando dados.
    fn write_sector(&self, sector: u16, data: &[u8]) -> Result<Vec<u8>> {
        let data = with_crc(data);
        let len = data.len() as u16;
        self.call(FEAT_ONBOARD, 6, &[(sector >> 8) as u8, sector as u8, 0, 0, (len >> 8) as u8, len as u8])?;
        let sent: Result<()> = (|| {
            for chunk in data.chunks(CHUNK) {
                let mut block = [0xFFu8; CHUNK];
                block[..chunk.len()].copy_from_slice(chunk);
                self.call(FEAT_ONBOARD, 7, &block)?;
            }
            Ok(())
        })();
        if let Err(e) = sent {
            let _ = self.call(FEAT_ONBOARD, 8, &[]);
            return Err(Error::msg(format!(
                "a gravação do setor 0x{sector:04x} foi interrompida ({e}); conecte o cabo e rode \"logihub mouse restore\""
            )));
        }
        self.call(FEAT_ONBOARD, 8, &[])?;
        if self.read_sector(sector, data.len())? != data {
            return Err(Error::msg(format!(
                "o setor 0x{sector:04x} não voltou igual ao gravado; conecte o cabo e rode \"logihub mouse restore\""
            )));
        }
        Ok(data)
    }

    /// Grava os perfis alterados (e o diretório, se mudar). A primeira gravação guarda uma cópia
    /// de cada setor tocado em `%APPDATA%\LogiHub\backups\mouse` (use `logihub mouse restore`).
    pub fn save_profiles(&self, profiles: &mut [Profile]) -> Result<()> {
        self.require_cable()?;
        let desc = self.description()?;
        let range = self.dpi_range().unwrap_or_default();
        for p in profiles.iter() {
            check_layout(desc.format, &p.original, &range)
                .map_err(|why| Error::msg(format!("não vou gravar: o perfil {} do mouse não bate com o layout conhecido ({why})", p.number)))?;
            check_layout(desc.format, &with_crc(&p.data), &range)
                .map_err(|why| Error::msg(format!("não vou gravar: a edição do perfil {} ficou inválida ({why})", p.number)))?;
        }
        let _lock = WriteLock::take();
        let size = desc.sector_size;
        let directory = self.read_sector(DIRECTORY, size)?;
        let directory_valid = crc_ok(&directory);
        self.backup(DIRECTORY, &directory);
        let mut directory_changed = false;
        for p in profiles.iter_mut() {
            if p.sector & ROM_SECTOR != 0 {
                p.sector = u16::from(p.number); // perfil de fábrica: ganha um setor do usuário
                directory_changed = true;
            } else if !p.dirty() {
                continue;
            }
            let before = self.read_sector(p.sector, size)?;
            self.backup(p.sector, &before);
            let written = self.write_sector(p.sector, &p.data)?;
            p.data = written.clone();
            p.original = written;
        }
        if directory_changed || !directory_valid {
            let mut table: Vec<u8> = Vec::new();
            for p in profiles.iter() {
                table.extend_from_slice(&p.sector.to_be_bytes());
                table.push(u8::from(p.enabled));
                table.push(0);
            }
            table.extend_from_slice(&[0xFF, 0xFF]);
            table.resize(size, 0xFF);
            self.write_sector(DIRECTORY, &table)?;
        }
        Ok(())
    }

    /// Grava de volta as cópias feitas antes da primeira alteração. Devolve quantos setores.
    pub fn restore_backups(&self) -> Result<usize> {
        self.require_cable()?;
        let _lock = WriteLock::take();
        let mut files: Vec<(u16, Vec<u8>)> = Vec::new();
        for entry in std::fs::read_dir(backup_dir()).map_err(|_| Error::msg("não há cópias de segurança deste mouse"))? {
            let entry = entry.map_err(|e| Error::msg(e.to_string()))?;
            let name = entry.file_name().to_string_lossy().to_string();
            if let Some(hex) = name.strip_prefix("sector_").and_then(|n| n.strip_suffix(".bin")) {
                if let Ok(sector) = u16::from_str_radix(hex, 16) {
                    let data = std::fs::read(entry.path()).map_err(|e| Error::msg(e.to_string()))?;
                    if crc_ok(&data) {
                        files.push((sector, data)); // cópia de um setor apagado/inválido não é regravada
                    }
                }
            }
        }
        files.sort_by_key(|f| std::cmp::Reverse(f.0)); // perfis antes do diretório (setor 0)
        for (sector, data) in &files {
            self.write_sector(*sector, data)?;
        }
        Ok(files.len())
    }
}

fn read_name(dev: &Device) -> Result<String> {
    let f = dev.feature(FEAT_NAME)?;
    let n = dev.request(f.index, 0, &[])?[0] as usize;
    let mut bytes: Vec<u8> = Vec::new();
    while bytes.len() < n {
        let chunk = dev.request(f.index, 1, &[bytes.len() as u8])?;
        let take = (n - bytes.len()).min(chunk.len());
        if take == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..take]);
    }
    Ok(String::from_utf8_lossy(&bytes).trim_end_matches(['\0', ' ']).to_string())
}

/// Pergunta aos slots 1-6 do receptor quem está lá; devolve o nome do G703 e deixa o `dev`
/// apontando para o slot dele.
fn find_in_receiver(dev: &mut Device) -> Option<String> {
    let normal = Duration::from_millis(2500);
    dev.set_timeout(Duration::from_millis(400));
    let mut found = None;
    for index in 1..=6u8 {
        dev.select_index(index);
        if dev.ping().is_err() {
            continue;
        }
        if let Ok(name) = read_name(dev) {
            if name.to_uppercase().contains("G703") {
                found = Some(name);
                break;
            }
        }
    }
    dev.set_timeout(normal);
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hidpp::mock::{device, reply};

    #[test]
    fn dpi_list_with_range() {
        // 200, depois "de 50 em 50" até 12000
        let r = parse_dpi_list(&[200, 0xE032, 12000, 0, 0, 0, 0]);
        assert_eq!(r, DpiRange { values: vec![], low: 200, high: 12000, step: 50 });
    }

    #[test]
    fn dpi_list_explicit_values() {
        let r = parse_dpi_list(&[800, 400, 1600, 0, 0, 0, 0]);
        assert_eq!(r.values, vec![400, 800, 1600]);
        assert_eq!((r.low, r.high), (400, 1600));
    }

    #[test]
    fn dpi_clamp_snaps_to_step_and_bounds() {
        let r = DpiRange { values: vec![], low: 200, high: 12000, step: 50 };
        assert_eq!(r.clamp(20000), 12000);
        assert_eq!(r.clamp(10), 200);
        assert_eq!(r.clamp(1620), 1600);
        assert_eq!(r.clamp(1625), 1650);
        let list = DpiRange { values: vec![400, 800, 1600], low: 400, high: 1600, step: 1 };
        assert_eq!(list.clamp(1200), 800);
    }

    #[test]
    fn crc_matches_lghub_vector() {
        // CRC-16/CCITT-FALSE de "123456789" = 0x29B1
        assert_eq!(crc_ccitt(b"123456789"), 0x29B1);
    }

    fn sector_with(levels: [u16; 5], default_slot: u8) -> Vec<u8> {
        let mut s = vec![0xFFu8; 255];
        s[0] = 1;
        s[P_DEFAULT_DPI] = default_slot;
        s[P_SHIFT_DPI] = 0;
        for (i, l) in levels.iter().enumerate() {
            s[P_DPI + 2 * i..P_DPI + 2 * i + 2].copy_from_slice(&l.to_le_bytes());
        }
        with_crc(&s)
    }

    #[test]
    fn profile_levels_ignore_unused() {
        let s = sector_with([800, 1600, 0xFFFF, 0, 6400], 1);
        assert_eq!(profile_dpi_levels(&s), [800, 1600, 0, 0, 6400]);
    }

    #[test]
    fn profile_sector_uses_directory_when_crc_ok_else_rom() {
        let mut dir = vec![0xFFu8; 255];
        dir[0..4].copy_from_slice(&[0x00, 0x05, 1, 0]); // perfil 1 no setor 5
        dir[4..8].copy_from_slice(&[0x00, 0x06, 1, 0]); // perfil 2 no setor 6
        dir[8..10].copy_from_slice(&[0xFF, 0xFF]);
        let crc = crc_ccitt(&dir[..253]);
        dir[253..255].copy_from_slice(&crc.to_be_bytes());
        assert_eq!(profile_sector(&dir, 1), 5);
        assert_eq!(profile_sector(&dir, 2), 6);
        let bad = vec![0xFFu8; 255];
        assert_eq!(profile_sector(&bad, 2), 0x0102);
    }

    /// Mouse falso: feature -> índice; guarda DPI, perfil e memória.
    fn fake(dpi: u16) -> (Mouse, std::rc::Rc<std::cell::RefCell<Vec<Vec<u8>>>>) {
        let mut dir = vec![0xFFu8; 255];
        dir[0..4].copy_from_slice(&[0x00, 0x01, 1, 0]);
        dir[4..6].copy_from_slice(&[0xFF, 0xFF]);
        let crc = crc_ccitt(&dir[..253]);
        dir[253..255].copy_from_slice(&crc.to_be_bytes());
        let profile = sector_with([800, 1600, 3200, 0, 0], 0);
        let (dev, written) = device(3, move |req| {
            let (idx, func) = (req[2], req[3] >> 4);
            let payload: Vec<u8> = match idx {
                0 => {
                    let id = (u16::from(req[4]) << 8) | u16::from(req[5]);
                    let index = match id {
                        FEAT_NAME => 1,
                        FEAT_DPI => 2,
                        FEAT_REPORT_RATE => 3,
                        FEAT_ONBOARD => 4,
                        FEAT_BATTERY_STATUS => 5,
                        _ => 0,
                    };
                    vec![index, 0, 0]
                }
                1 => match func {
                    0 => vec![4],
                    _ => b"G703".to_vec(),
                },
                2 => match func {
                    1 => {
                        let mut p = vec![0u8];
                        for w in [200u16, 0xE032, 12000, 0] {
                            p.extend_from_slice(&w.to_be_bytes());
                        }
                        p
                    }
                    2 => vec![0, (dpi >> 8) as u8, dpi as u8],
                    _ => vec![0],
                },
                3 => match func {
                    0 => vec![0b0000_1011], // 1000, 500, 333... bits 0,1,3 -> 1000, 500, 250
                    1 => vec![1],
                    _ => vec![],
                },
                4 => match func {
                    0 => vec![1, 3, 3, 5, 1, 16, 0, 0, 255],
                    4 => vec![0, 1],
                    11 => vec![1],
                    5 => {
                        let sector = (usize::from(req[4]) << 8) | usize::from(req[5]);
                        let at = (usize::from(req[6]) << 8) | usize::from(req[7]);
                        let data = if sector == 0 { &dir } else { &profile };
                        data[at..at + 16].to_vec()
                    }
                    _ => vec![],
                },
                5 => vec![72, 0, 0],
                _ => vec![],
            };
            vec![reply(req, &payload)]
        });
        (Mouse::from_device(dev, "G703".into(), 0xC087, false), written)
    }

    #[test]
    fn reads_dpi_range_and_current() {
        let (m, _) = fake(1600);
        assert_eq!(m.dpi().unwrap(), 1600);
        let r = m.dpi_range().unwrap();
        assert_eq!((r.low, r.high, r.step), (200, 12000, 50));
    }

    #[test]
    fn set_dpi_clamps_and_sends_big_endian() {
        let (m, written) = fake(800);
        assert_eq!(m.set_dpi(20000).unwrap(), 12000);
        let sent = written.borrow().last().unwrap().clone();
        assert_eq!(&sent[2..8], &[2, 0x33, 0, 0x2E, 0xE0, 0]);
        assert_eq!(sent[3] >> 4, 3);
    }

    #[test]
    fn reads_rates_and_battery() {
        let (m, _) = fake(800);
        assert_eq!(m.report_rates().unwrap(), vec![1000, 500, 250]);
        assert_eq!(m.report_rate().unwrap(), 1000);
        assert!(m.set_report_rate(333).is_err());
        let b = m.battery().unwrap();
        assert_eq!(b.percent, Some(72));
        assert_eq!(b.text(), "72% (descarregando)");
    }

    #[test]
    fn onboard_reports_active_level() {
        let (m, _) = fake(800);
        let o = m.onboard().unwrap();
        assert_eq!((o.profile, o.slot), (1, 1));
        assert_eq!(o.levels, [800, 1600, 3200, 0, 0]);
        assert_eq!(o.current_dpi(), Some(1600));
    }

    #[test]
    fn dpi_button_event_resolves_dpi_from_profile() {
        let (m, _) = fake(800);
        m.dev.feature(FEAT_ONBOARD).unwrap();
        let ev = Event { feature_index: 4, event: 1, params: [0; 16] };
        assert_eq!(m.dpi_from_event(&ev), Some(1600));
        // Evento de outra feature não é DPI.
        let other = Event { feature_index: 3, event: 0, params: [0; 16] };
        assert_eq!(m.dpi_from_event(&other), None);
    }

    #[test]
    fn dpi_event_from_2201_uses_payload() {
        let (m, _) = fake(800);
        m.dev.feature(FEAT_DPI).unwrap();
        let mut params = [0u8; 16];
        params[1] = 0x0C;
        params[2] = 0x80; // 3200
        let ev = Event { feature_index: 2, event: 0, params };
        assert_eq!(m.dpi_from_event(&ev), Some(3200));
    }

    /// Mouse falso com memória gravável (0x8100 fn 6/7/8).
    fn fake_rw() -> (Mouse, std::rc::Rc<std::cell::RefCell<std::collections::HashMap<u16, Vec<u8>>>>) {
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::rc::Rc;
        let mem: Rc<RefCell<HashMap<u16, Vec<u8>>>> = Rc::new(RefCell::new(HashMap::new()));
        mem.borrow_mut().insert(0, vec![0xFF; 255]); // diretório apagado: roda os perfis de fábrica
        mem.borrow_mut().insert(0x0101, sector_with([800, 1600, 3200, 0, 0], 0));
        let pending: Rc<RefCell<(u16, Vec<u8>)>> = Rc::new(RefCell::new((0, vec![])));
        let (m2, p2) = (mem.clone(), pending.clone());
        let (dev, _) = device(3, move |req| {
            let (idx, func) = (req[2], req[3] >> 4);
            let payload: Vec<u8> = match (idx, func) {
                (0, _) => {
                    let id = (u16::from(req[4]) << 8) | u16::from(req[5]);
                    vec![if id == FEAT_ONBOARD { 4 } else { 0 }, 0, 0]
                }
                (4, 0) => vec![1, 3, 1, 1, 1, 16, 0, 0, 255],
                (4, 2) => vec![1],
                (4, 4) => vec![0, 1],
                (4, 5) => {
                    let sector = (u16::from(req[4]) << 8) | u16::from(req[5]);
                    let at = (usize::from(req[6]) << 8) | usize::from(req[7]);
                    m2.borrow().get(&sector).map(|d| d[at..at + 16].to_vec()).unwrap_or_else(|| vec![0xFF; 16])
                }
                (4, 6) => {
                    let sector = (u16::from(req[4]) << 8) | u16::from(req[5]);
                    *p2.borrow_mut() = (sector, vec![]);
                    vec![]
                }
                (4, 7) => {
                    p2.borrow_mut().1.extend_from_slice(&req[4..20]);
                    vec![]
                }
                (4, 8) => {
                    let (sector, mut buf) = p2.borrow().clone();
                    buf.truncate(255);
                    m2.borrow_mut().insert(sector, buf);
                    vec![]
                }
                _ => vec![],
            };
            vec![reply(req, &payload)]
        });
        (Mouse::from_device(dev, "G703".into(), 0xC087, false), mem)
    }

    #[test]
    fn edits_levels_and_led_and_saves_with_directory() {
        std::env::set_var("XDG_CONFIG_HOME", std::env::temp_dir().join("logihub-test-cfg"));
        let (m, mem) = fake_rw();
        let mut ps = m.load_profiles().unwrap();
        assert_eq!(ps.len(), 1);
        assert_eq!(ps[0].sector, 0x0101);
        assert_eq!(ps[0].levels(), [800, 1600, 3200, 0, 0]);
        ps[0].set_dpi(3, 6400);
        ps[0].set_shift_slot(3);
        ps[0].set_led(1, Led::build(LED_BREATHING, (0, 0x88, 255), 4000, 80));
        ps[0].set_led(0, Led::off());
        assert!(ps[0].dirty());
        m.save_profiles(&mut ps).unwrap();
        assert_eq!(ps[0].sector, 1);
        assert!(crc_ok(&mem.borrow()[&1]));
        assert!(crc_ok(&mem.borrow()[&0]), "diretório novo com CRC válido");
        let again = m.load_profiles().unwrap();
        assert_eq!(again[0].sector, 1);
        assert_eq!(again[0].levels(), [800, 1600, 3200, 6400, 0]);
        assert_eq!(again[0].shift_slot(), 3);
        let l = again[0].led(1);
        assert_eq!((l.effect(), l.color(), l.period(), l.brightness()), (LED_BREATHING, (0, 0x88, 255), 4000, 80));
        assert_eq!(again[0].led(0).effect(), LED_OFF);
    }

    #[test]
    fn actions_parse_describe_and_round_trip() {
        for (id, _, bytes) in PRESETS {
            let a = Action::parse(id).unwrap();
            assert_eq!(a.0, *bytes);
            assert_eq!(a.id().as_deref(), Some(*id));
        }
        let k = Action::parse("key:Ctrl+Shift+A").unwrap();
        assert_eq!(k.0, [0x80, 0x02, 0x03, 0x04]);
        assert_eq!(k.id().as_deref(), Some("key:ctrl+shift+a"));
        assert_eq!(k.describe(), "Tecla ctrl+shift+A");
        assert_eq!(Action::parse("key:f13").unwrap().0, [0x80, 0x02, 0, 0x68]);
        assert_eq!(Action::parse("key:alt+enter").unwrap().0, [0x80, 0x02, 0x04, 0x28]);
        assert!(Action::parse("key:ctrl").is_err());
        assert!(Action::parse("key:a+b").is_err());
        assert!(Action::parse("voar").is_err());
        assert_eq!(Action([0, 1, 2, 3]).describe(), "Macro");
        assert_eq!(Action::LEFT_CLICK.describe(), "Clique esquerdo");
    }

    #[test]
    fn edits_buttons_saves_and_keeps_layout_valid() {
        std::env::set_var("XDG_CONFIG_HOME", std::env::temp_dir().join("logihub-test-cfg"));
        let (m, _mem) = fake_rw();
        let mut ps = m.load_profiles().unwrap();
        ps[0].set_button(0, Action::LEFT_CLICK, false);
        let before = ps[0].data.clone();
        ps[0].set_button(3, Action::parse("dpi-up").unwrap(), false);
        ps[0].set_button(4, Action::parse("key:ctrl+c").unwrap(), true);
        assert!(ps[0].has_primary_click(5));
        m.save_profiles(&mut ps).unwrap();
        let again = m.load_profiles().unwrap();
        assert_eq!(again[0].button(3, false).id().as_deref(), Some("dpi-up"));
        assert_eq!(again[0].button(4, true).id().as_deref(), Some("key:ctrl+c"));
        // só os bytes dos botões (e o CRC) mudaram
        let changed: Vec<usize> = (0..before.len()).filter(|i| before[*i] != again[0].data[*i]).collect();
        assert!(changed.iter().all(|i| (44..48).contains(i) || (112..116).contains(i) || *i >= before.len() - 2), "{changed:?}");
        let mut p = again[0].clone();
        for i in 0..5 {
            p.set_button(i, Action::parse("disabled").unwrap(), false);
        }
        assert!(!p.has_primary_click(5));
    }

    #[test]
    fn led_builders_match_lghub_layout() {
        assert_eq!(Led::build(LED_FIXED, (1, 2, 3), 0, 0).raw[..5], [1, 1, 2, 3, 0]);
        assert_eq!(Led::build(LED_CYCLE, (0, 0, 0), 10000, 50).raw[..9], [3, 0, 0, 0, 0, 0, 0x27, 0x10, 50]);
        assert_eq!(Led::build(LED_BREATHING, (9, 8, 7), 3000, 100).raw[..8], [0x0A, 9, 8, 7, 0x0B, 0xB8, 0, 100]);
    }

    #[test]
    fn layout_check_accepts_good_and_rejects_unknown() {
        let range = DpiRange { values: vec![], low: 200, high: 12000, step: 50 };
        let good = sector_with([800, 1600, 3200, 0, 0], 0);
        assert!(check_layout(3, &good, &range).is_ok());
        assert!(check_layout(1, &good, &range).unwrap_err().contains("formato"));
        let mut bad_button = good.clone();
        bad_button[P_BUTTONS] = 0x42;
        let bad_button = with_crc(&bad_button);
        assert!(check_layout(3, &bad_button, &range).unwrap_err().contains("botão"));
        let out_of_range = sector_with([800, 30000, 0, 0, 0], 0);
        assert!(check_layout(3, &out_of_range, &range).unwrap_err().contains("faixa"));
        let mut no_crc = good.clone();
        no_crc[10] ^= 1;
        assert!(check_layout(3, &no_crc, &range).unwrap_err().contains("CRC"));
    }

    #[test]
    fn refuses_flash_writes_through_the_receiver_and_wrong_formats() {
        std::env::set_var("XDG_CONFIG_HOME", std::env::temp_dir().join("logihub-test-cfg"));
        let (mut m, mem) = fake_rw();
        let before = mem.borrow().clone();
        let mut ps = m.load_profiles().unwrap();
        ps[0].set_dpi(0, 1000);
        m.via_receiver = true;
        let err = m.save_profiles(&mut ps).unwrap_err().to_string();
        assert!(err.contains("cabo"), "{err}");
        assert_eq!(*mem.borrow(), before, "nada foi gravado");
        assert!(m.restore_backups().is_err());
        m.via_receiver = false;
        assert!(m.save_profiles(&mut ps).is_ok());
    }
}
