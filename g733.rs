//! Recursos do headset Logitech G733 sobre HID++ 2.0: iluminação (0x8070),
//! equalizador (0x8310), sidetone (0x8300), bateria e auto-desligar (0x1F20),
//! firmware (0x0003) e nome do dispositivo (0x0005).

use std::cell::{Cell, RefCell};

use crate::eq::EqInfo;
use crate::hidpp::{self, Device, Error, Result};
use crate::lights::Zone;

pub const VENDOR_ID: u16 = 0x046D;
/// Página vendor HID++ da Logitech no dongle LIGHTSPEED.
pub const USAGE_PAGE: u16 = 0xFF43;
/// Headsets respondem no índice "direto".
pub const DEVICE_INDEX: u8 = 0xFF;
/// Variantes conhecidas do dongle do G733.
pub const PRODUCT_IDS: [u16; 3] = [0x0AB5, 0x0AFE, 0x0B1F];

pub const FEAT_FIRMWARE: u16 = 0x0003;
pub const FEAT_NAME: u16 = 0x0005;
pub const FEAT_GKEYS: u16 = 0x8010;
pub const FEAT_LEDS: u16 = 0x8070;
pub const FEAT_SIDETONE: u16 = 0x8300;
pub const FEAT_EQ: u16 = 0x8310;
pub const FEAT_ADC: u16 = 0x1F20;

pub fn feature_name(id: u16) -> &'static str {
    match id {
        0x0000 => "Root",
        0x0001 => "FeatureSet",
        FEAT_FIRMWARE => "Versão de firmware",
        FEAT_NAME => "Nome do dispositivo",
        FEAT_GKEYS => "Teclas G",
        FEAT_LEDS => "Efeitos de cor dos LEDs",
        FEAT_SIDETONE => "Sidetone",
        FEAT_EQ => "Equalizador",
        FEAT_ADC => "Tensão da bateria / energia",
        _ => "",
    }
}

pub fn clamp(v: i32, lo: i32, hi: i32) -> i32 {
    v.max(lo).min(hi)
}

pub struct Headset {
    pub(crate) dev: Device,
    pub product_id: u16,
    pub(crate) zones: RefCell<Option<Vec<Zone>>>,
    pub(crate) led_caps: Cell<u16>,
    pub(crate) eq_info: RefCell<Option<EqInfo>>,
}

impl Headset {
    /// Constrói um `Headset` sobre um `Device` já aberto (usado nos testes).
    pub fn from_device(dev: Device, product_id: u16) -> Self {
        Headset {
            dev,
            product_id,
            zones: RefCell::new(None),
            led_caps: Cell::new(0),
            eq_info: RefCell::new(None),
        }
    }

    /// Procura o dongle e abre a interface HID++ dele.
    pub fn open() -> Result<Self> {
        let mut last_err = Error::NotFound;
        for pid in PRODUCT_IDS {
            match hidpp::open(VENDOR_ID, pid, USAGE_PAGE, DEVICE_INDEX) {
                Ok(d) => return Ok(Self::from_device(d, pid)),
                Err(Error::NotFound) => {}
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    /// Confere se o fone (não só o dongle) responde.
    pub fn ping(&self) -> Result<()> {
        self.dev.ping()
    }

    pub(crate) fn call(&self, id: u16, func: u8, params: &[u8]) -> Result<hidpp::Payload> {
        let f = self.dev.feature(id)?;
        self.dev.request(f.index, func, params)
    }

    /// Chamada crua a uma feature (por ID).
    pub fn raw(&self, id: u16, func: u8, params: &[u8]) -> Result<hidpp::Payload> {
        self.call(id, func, params)
    }

    // --- informações do dispositivo ------------------------------------------------

    pub fn features(&self) -> (Vec<FeatureInfo>, Option<Error>) {
        let (fs, err) = self.dev.list_features();
        let out = fs
            .into_iter()
            .map(|f| FeatureInfo { index: f.index, id: f.id, version: f.version, name: feature_name(f.id) })
            .collect();
        (out, err)
    }

    pub fn name(&self) -> Result<String> {
        let r = self.call(FEAT_NAME, 0, &[])?;
        let n = r[0] as usize;
        let mut b: Vec<u8> = Vec::new();
        while b.len() < n {
            let chunk = self.call(FEAT_NAME, 1, &[b.len() as u8])?;
            let take = (n - b.len()).min(chunk.len());
            if take == 0 {
                break;
            }
            b.extend_from_slice(&chunk[..take]);
        }
        Ok(String::from_utf8_lossy(&b).trim_end_matches(['\0', ' ']).to_string())
    }

    pub fn firmware(&self) -> Result<Vec<Firmware>> {
        let r = self.call(FEAT_FIRMWARE, 0, &[])?;
        let mut out = Vec::new();
        for i in 0..(r[0] as usize).min(8) {
            let e = self.call(FEAT_FIRMWARE, 1, &[i as u8])?;
            out.push(parse_firmware(&e));
        }
        Ok(out)
    }

    // --- sidetone (0x8300) ---------------------------------------------------------

    /// Nível de retorno do microfone, 0-100.
    pub fn sidetone(&self) -> Result<i32> {
        Ok(i32::from(self.call(FEAT_SIDETONE, 0, &[])?[0]))
    }

    pub fn set_sidetone(&self, level: i32) -> Result<()> {
        self.call(FEAT_SIDETONE, 1, &[clamp(level, 0, 100) as u8]).map(|_| ())
    }

    // --- auto-desligar (0x1F20 v2+) ------------------------------------------------

    /// Minutos de inatividade até o fone se desligar (0 = nunca).
    pub fn auto_off(&self) -> Result<i32> {
        let f = self.dev.feature(FEAT_ADC)?;
        if f.version < 2 {
            return Err(Error::Unsupported("auto-desligar exige 0x1F20 v2+".into()));
        }
        Ok(i32::from(self.dev.request(f.index, 1, &[])?[0]))
    }

    pub fn set_auto_off(&self, minutes: i32) -> Result<()> {
        let f = self.dev.feature(FEAT_ADC)?;
        if f.version < 2 {
            return Err(Error::Unsupported("auto-desligar exige 0x1F20 v2+".into()));
        }
        self.dev.request(f.index, 2, &[clamp(minutes, 0, 255) as u8]).map(|_| ())
    }

    // --- bateria (0x1F20) ----------------------------------------------------------

    pub fn battery(&self) -> Result<Battery> {
        Ok(parse_battery(&self.call(FEAT_ADC, 0, &[])?))
    }
}

pub struct FeatureInfo {
    pub index: u8,
    pub id: u16,
    pub version: u8,
    pub name: &'static str,
}

/// Uma entidade de firmware reportada por 0x0003.
pub struct Firmware {
    pub kind: String,
    pub name: String,
    pub version: String,
}

impl std::fmt::Display for Firmware {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = format!("{} {} {}", self.kind, self.name, self.version);
        // Remove espaços duplicados deixados por campos vazios.
        write!(f, "{}", s.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

pub fn parse_firmware(e: &[u8]) -> Firmware {
    if e.len() < 8 {
        return Firmware { kind: "?".into(), name: String::new(), version: String::new() };
    }
    match e[0] & 0x0F {
        k @ (0 | 1) => {
            let kind = if k == 1 { "Bootloader" } else { "Firmware" };
            let mut version = format!("{:02X}.{:02X}", e[4], e[5]);
            let build = (u16::from(e[6]) << 8) | u16::from(e[7]);
            if build != 0 {
                version.push_str(&format!(".B{build:04X}"));
            }
            let name = String::from_utf8_lossy(&e[1..4]).trim_matches('\0').trim().to_string();
            Firmware { kind: kind.into(), name, version }
        }
        2 => Firmware { kind: "Hardware".into(), name: String::new(), version: format!("rev {}", e[1]) },
        _ => Firmware { kind: "Outro".into(), name: String::new(), version: String::new() },
    }
}

/// Leitura da feature 0x1F20 (medição ADC).
pub struct Battery {
    pub millivolts: i32,
    /// Estimativa a partir da curva de tensão.
    pub percent: i32,
    /// Fone ligado e conectado.
    pub active: bool,
    pub charging: bool,
}

/// Curva tensão → porcentagem da família G633/G733 (vinda do HeadsetControl).
const BATTERY_CURVE: [(i32, i32); 8] =
    [(4100, 100), (3950, 80), (3850, 60), (3750, 40), (3650, 20), (3500, 10), (3300, 5), (3150, 0)];

/// Interpola linearmente a curva da bateria.
pub fn estimate_percent(mv: i32) -> i32 {
    if mv >= BATTERY_CURVE[0].0 {
        return 100;
    }
    for i in 1..BATTERY_CURVE.len() {
        let (hi_mv, hi_pct) = BATTERY_CURVE[i - 1];
        let (lo_mv, lo_pct) = BATTERY_CURVE[i];
        if mv >= lo_mv {
            return lo_pct + (mv - lo_mv) * (hi_pct - lo_pct) / (hi_mv - lo_mv);
        }
    }
    0
}

/// Decodifica a resposta (ou evento) de getMeasurement de 0x1F20.
pub fn parse_battery(p: &[u8]) -> Battery {
    if p.len() < 3 {
        return Battery { millivolts: 0, percent: 0, active: false, charging: false };
    }
    let mv = (i32::from(p[0]) << 8) | i32::from(p[1]);
    Battery {
        millivolts: mv,
        percent: estimate_percent(mv),
        active: p[2] & 0x01 != 0 && mv > 0,
        charging: p[2] & 0x02 != 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_curve_points() {
        assert_eq!(estimate_percent(4200), 100);
        assert_eq!(estimate_percent(4100), 100);
        assert_eq!(estimate_percent(3950), 80);
        assert_eq!(estimate_percent(3750), 40);
        assert_eq!(estimate_percent(3150), 0);
        assert_eq!(estimate_percent(3000), 0);
        // meio do trecho 3950..3850 (80..60) = 70
        assert_eq!(estimate_percent(3900), 70);
    }

    #[test]
    fn battery_parse() {
        let b = parse_battery(&[0x0E, 0x76, 0x01]); // 3702 mV, ativo
        assert_eq!(b.millivolts, 3702);
        assert!(b.active && !b.charging);
        let c = parse_battery(&[0x0F, 0xA0, 0x03]); // 4000 mV, carregando
        assert!(c.active && c.charging);
        assert!(!parse_battery(&[0, 0, 1]).active);
        assert!(!parse_battery(&[1]).active);
    }

    #[test]
    fn firmware_parse() {
        let fw = parse_firmware(&[0, b'R', b'B', b'M', 0x01, 0x02, 0x00, 0x2A]);
        assert_eq!(fw.to_string(), "Firmware RBM 01.02.B002A");
        let hw = parse_firmware(&[2, 7, 0, 0, 0, 0, 0, 0]);
        assert_eq!(hw.to_string(), "Hardware rev 7");
    }

    // Vetores de referência copiados dos testes do projeto original (Go),
    // capturados de um G733 real.
    #[test]
    fn go_reference_vectors() {
        for (mv, want) in [(5000, 100), (4100, 100), (3750, 40), (3735, 37), (3650, 20), (3150, 0), (0, 0)] {
            assert_eq!(estimate_percent(mv), want, "{mv} mV");
        }
        let b = parse_battery(&[0x0e, 0x97, 0x01]);
        assert_eq!((b.millivolts, b.active, b.charging), (3735, true, false));
        let c = parse_battery(&[0x10, 0x00, 0x03]);
        assert!(c.charging && c.active);
        let fw = parse_firmware(&[0x00, 0x55, 0x31, 0x20, 0x37, 0x00, 0x01, 0x31, 0x01, 0x0a, 0xb5]);
        assert_eq!((fw.kind.as_str(), fw.name.as_str(), fw.version.as_str()), ("Firmware", "U1", "37.00.B0131"));
    }
}
