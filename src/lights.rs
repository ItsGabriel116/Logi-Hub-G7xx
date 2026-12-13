//! Iluminação do G733 (feature HID++ 0x8070): zonas, efeitos e cores.

use std::fmt;

use crate::g733::{clamp, Headset, FEAT_LEDS};
use crate::hidpp::{Error, Result};

/// Identificador de efeito definido pela feature 0x8070.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Effect(pub u16);

impl Effect {
    pub const OFF: Effect = Effect(0x0000);
    pub const STATIC: Effect = Effect(0x0001);
    pub const PULSE: Effect = Effect(0x0002);
    pub const CYCLE: Effect = Effect(0x0003);
    pub const BREATHE: Effect = Effect(0x000A);

    /// Nome do efeito em português (rótulo da interface).
    pub fn label(self) -> String {
        match self {
            Effect::OFF => "Desligado".into(),
            Effect::STATIC => "Fixo".into(),
            Effect::BREATHE => "Respirar".into(),
            Effect::CYCLE => "Ciclo de cores".into(),
            Effect::PULSE => "Pulso".into(),
            Effect(n) => format!("0x{n:04x}"),
        }
    }

    /// O efeito tem parâmetro de cor?
    pub fn uses_color(self) -> bool {
        matches!(self, Effect::STATIC | Effect::BREATHE | Effect::PULSE)
    }

    /// Período padrão (ms) quando nenhum é informado.
    pub fn default_period(self) -> i32 {
        if self == Effect::CYCLE {
            10000
        } else {
            4000
        }
    }
}

impl fmt::Display for Effect {
    /// Nome estável, sem tradução (usado em `info`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Effect::OFF => write!(f, "off"),
            Effect::STATIC => write!(f, "static"),
            Effect::PULSE => write!(f, "pulse"),
            Effect::CYCLE => write!(f, "cycle"),
            Effect::BREATHE => write!(f, "breathe"),
            Effect(n) => write!(f, "0x{n:04x}"),
        }
    }
}

/// Uma zona de LED e os efeitos que ela suporta.
#[derive(Clone, Debug)]
pub struct Zone {
    pub index: u8,
    pub location: u16,
    pub effects: Vec<Effect>,
    /// ID do efeito -> índice do efeito nesta zona.
    slots: Vec<(Effect, u8)>,
}

impl Zone {
    /// Identificador estável: logo, strips, zoneN.
    pub fn id(&self) -> String {
        match self.location & 0xFF {
            0x01 => "strips".into(),
            0x02 => "logo".into(),
            _ => format!("zone{}", self.index),
        }
    }

    pub fn name(&self) -> String {
        match self.location & 0xFF {
            0x01 => "Faixas".into(),
            0x02 => "Logo".into(),
            _ => format!("Zona {}", self.index),
        }
    }

    pub fn slot(&self, e: Effect) -> Option<u8> {
        self.slots.iter().find(|(id, _)| *id == e).map(|(_, s)| *s)
    }

    pub fn supports(&self, e: Effect) -> bool {
        self.slot(e).is_some()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Multiplica a cor por pct/100.
    pub fn scale(self, pct: i32) -> Rgb {
        let pct = clamp(pct, 0, 100);
        let f = |v: u8| ((i32::from(v) * pct + 50) / 100) as u8;
        Rgb { r: f(self.r), g: f(self.g), b: f(self.b) }
    }
}

/// Cores nomeadas; os dois nomes (EN/PT) são aceitos como entrada.
pub const NAMED_COLORS: [(&str, &str, Rgb); 12] = [
    ("red", "vermelho", Rgb { r: 0xFF, g: 0x00, b: 0x00 }),
    ("orange", "laranja", Rgb { r: 0xFF, g: 0x5A, b: 0x00 }),
    ("yellow", "amarelo", Rgb { r: 0xFF, g: 0xD0, b: 0x00 }),
    ("green", "verde", Rgb { r: 0x00, g: 0xFF, b: 0x30 }),
    ("cyan", "ciano", Rgb { r: 0x00, g: 0xE5, b: 0xFF }),
    ("logitech", "logitech", Rgb { r: 0x00, g: 0xB6, b: 0xFF }),
    ("blue", "azul", Rgb { r: 0x00, g: 0x30, b: 0xFF }),
    ("purple", "roxo", Rgb { r: 0x8A, g: 0x2B, b: 0xE2 }),
    ("magenta", "magenta", Rgb { r: 0xFF, g: 0x00, b: 0xC8 }),
    ("pink", "rosa", Rgb { r: 0xFF, g: 0x4F, b: 0x9A }),
    ("white", "branco", Rgb { r: 0xFF, g: 0xFF, b: 0xFF }),
    ("warm", "quente", Rgb { r: 0xFF, g: 0xB4, b: 0x6B }),
];

/// Aceita RRGGBB, #RRGGBB, #RGB ou o nome de uma cor.
pub fn parse_color(s: &str) -> Result<Rgb> {
    let s = s.trim().to_lowercase();
    for (en, pt, c) in NAMED_COLORS {
        if s == en || s == pt {
            return Ok(c);
        }
    }
    let bad = || Error::msg(format!("cor inválida {s:?} (use RRGGBB ou um nome)"));
    let h = s.strip_prefix('#').unwrap_or(&s);
    if !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let expanded: String = match h.len() {
        3 => h.chars().flat_map(|c| [c, c]).collect(),
        6 => h.to_string(),
        _ => return Err(bad()),
    };
    let byte = |i: usize| u8::from_str_radix(&expanded[i..i + 2], 16).map_err(|_| bad());
    Ok(Rgb { r: byte(0)?, g: byte(2)?, b: byte(4)? })
}

/// Estado completo de uma zona.
#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub effect: Effect,
    /// Cor base (antes do brilho).
    pub color: Rgb,
    pub period_ms: i32,
    /// 0-100: escala a cor no efeito fixo, intensidade nos demais.
    pub brightness: i32,
}

impl Light {
    pub fn new(effect: Effect) -> Self {
        Light { effect, color: Rgb::default(), period_ms: effect.default_period(), brightness: 100 }
    }
}

impl fmt::Display for Light {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = self.effect.label();
        let secs = f64::from(self.period_ms) / 1000.0;
        match self.effect {
            Effect::STATIC => write!(f, "{label} {} {}%", self.color.hex(), self.brightness),
            Effect::BREATHE => write!(f, "{label} {} {secs:.1}s {}%", self.color.hex(), self.brightness),
            Effect::CYCLE => write!(f, "{label} {secs:.1}s {}%", self.brightness),
            _ => write!(f, "{label}"),
        }
    }
}

// --- iluminação escolhida, guardada em disco ----------------------------------------------
//
// O `watch` reaplica a iluminação quando o fone volta. Antes ele só capturava o que o fone
// mostrava ao iniciar; depois de atualizar o programa (ou reiniciar o monitor com o fone já
// resetado) ele capturava o padrão de fábrica e a escolha se perdia. Agora a última escolha fica
// em `lights.txt` e o monitor a lê de lá.

/// Arquivo com a última iluminação escolhida pelo usuário.
pub fn saved_path() -> std::path::PathBuf {
    crate::voice::config_dir().join("lights.txt")
}

/// Uma linha por zona: `zone=1 effect=3 color=00B6FF period=4000 brightness=100`.
pub fn format_saved(lights: &[(u8, Light)]) -> String {
    let mut out = String::new();
    for (zone, l) in lights {
        out.push_str(&format!(
            "zone={zone} effect={} color={:02X}{:02X}{:02X} period={} brightness={}\n",
            l.effect.0, l.color.r, l.color.g, l.color.b, l.period_ms, l.brightness
        ));
    }
    out
}

/// Lê o texto de `format_saved`; linhas inválidas são ignoradas.
pub fn parse_saved(text: &str) -> Vec<(u8, Light)> {
    let mut out = Vec::new();
    'lines: for line in text.lines() {
        let (mut zone, mut effect, mut color, mut period, mut bright) = (None, None, None, None, None);
        for part in line.split_whitespace() {
            let Some((k, v)) = part.split_once('=') else { continue 'lines };
            match k {
                "zone" => zone = v.parse::<u8>().ok(),
                "effect" => effect = v.parse::<u16>().ok(),
                "color" => color = parse_color(v).ok(),
                "period" => period = v.parse::<i32>().ok(),
                "brightness" => bright = v.parse::<i32>().ok(),
                _ => {}
            }
        }
        if let (Some(zone), Some(effect), Some(period), Some(brightness)) = (zone, effect, period, bright) {
            out.push((zone, Light { effect: Effect(effect), color: color.unwrap_or_default(), period_ms: period, brightness }));
        }
    }
    out
}

pub fn load_saved() -> Vec<(u8, Light)> {
    std::fs::read_to_string(saved_path()).map(|t| parse_saved(&t)).unwrap_or_default()
}

/// Guarda `updates` por cima do que já estava salvo (zonas não citadas permanecem).
pub fn save_lights(updates: &[(u8, Light)]) -> std::io::Result<()> {
    let mut all = load_saved();
    for (zone, light) in updates {
        match all.iter_mut().find(|(z, _)| z == zone) {
            Some(slot) => slot.1 = *light,
            None => all.push((*zone, *light)),
        }
    }
    all.sort_by_key(|(z, _)| *z);
    let path = saved_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, format_saved(&all))
}

/// Monta o bloco de 10 bytes de parâmetros do setZoneEffect.
pub fn encode_light(l: &Light) -> [u8; 10] {
    let mut p = [0u8; 10];
    let bright = clamp(l.brightness, 0, 100);
    let mut period = clamp(l.period_ms, 0, 0xFFFF) as u16;
    if period == 0 {
        period = l.effect.default_period() as u16;
    }
    match l.effect {
        Effect::STATIC => {
            let c = l.color.scale(bright);
            p[0] = c.r;
            p[1] = c.g;
            p[2] = c.b;
        }
        Effect::BREATHE | Effect::PULSE => {
            p[0] = l.color.r;
            p[1] = l.color.g;
            p[2] = l.color.b;
            p[3] = (period >> 8) as u8;
            p[4] = period as u8;
            p[5] = 0; // forma de onda: padrão
            p[6] = bright as u8;
        }
        Effect::CYCLE => {
            p[5] = (period >> 8) as u8;
            p[6] = period as u8;
            p[7] = bright as u8;
        }
        _ => {}
    }
    p
}

/// Interpreta o bloco de parâmetros devolvido por getZoneEffect.
pub fn decode_light(e: Effect, p: &[u8]) -> Light {
    let mut l = Light::new(e);
    if p.len() < 10 {
        return l;
    }
    match e {
        Effect::STATIC => l.color = Rgb { r: p[0], g: p[1], b: p[2] },
        Effect::BREATHE | Effect::PULSE => {
            l.color = Rgb { r: p[0], g: p[1], b: p[2] };
            let v = (i32::from(p[3]) << 8) | i32::from(p[4]);
            if v > 0 {
                l.period_ms = v;
            }
            if p[6] > 0 {
                l.brightness = i32::from(p[6]);
            }
        }
        Effect::CYCLE => {
            let v = (i32::from(p[5]) << 8) | i32::from(p[6]);
            if v > 0 {
                l.period_ms = v;
            }
            if p[7] > 0 {
                l.brightness = i32::from(p[7]);
            }
        }
        _ => {}
    }
    l
}

/// Zona sem efeitos, só para testes de outros módulos.
#[cfg(test)]
pub fn test_zone(index: u8, location: u16) -> Zone {
    Zone { index, location, effects: Vec::new(), slots: Vec::new() }
}

impl Headset {
    /// Descobre as zonas de LED e os efeitos de cada uma (com cache).
    pub fn zones(&self) -> Result<Vec<Zone>> {
        if let Some(z) = self.zones.borrow().as_ref() {
            return Ok(z.clone());
        }
        let info = self.call(FEAT_LEDS, 0, &[])?;
        let caps = (u16::from(info[3]) << 8) | u16::from(info[4]);
        let mut zones = Vec::new();
        for z in 0..(info[0] as usize).min(8) {
            let zi = self.call(FEAT_LEDS, 1, &[z as u8, 0xFF, 0x00])?;
            let mut zone = Zone {
                index: z as u8,
                location: (u16::from(zi[1]) << 8) | u16::from(zi[2]),
                effects: Vec::new(),
                slots: Vec::new(),
            };
            for e in 0..(zi[3] as usize).min(16) {
                let ei = self.call(FEAT_LEDS, 2, &[z as u8, e as u8, 0x00])?;
                let id = Effect((u16::from(ei[2]) << 8) | u16::from(ei[3]));
                zone.slots.push((id, e as u8));
                zone.effects.push(id);
            }
            zones.push(zone);
        }
        self.led_caps.set(caps);
        *self.zones.borrow_mut() = Some(zones.clone());
        Ok(zones)
    }

    fn zone(&self, index: u8) -> Result<Zone> {
        self.zones()?
            .into_iter()
            .find(|z| z.index == index)
            .ok_or_else(|| Error::msg(format!("a zona {index} não existe")))
    }

    /// getZoneEffect é suportado?
    #[allow(dead_code)]
    pub fn lights_readable(&self) -> bool {
        self.zones().is_ok() && self.led_caps.get() & 0x01 != 0
    }

    /// Lê o efeito atual de uma zona.
    pub fn light(&self, index: u8) -> Result<Light> {
        let z = self.zone(index)?;
        let r = self.call(FEAT_LEDS, 0xE, &[index])?;
        let slot = r[1];
        match z.slots.iter().find(|(_, s)| *s == slot) {
            Some((id, _)) => Ok(decode_light(*id, &r[2..12])),
            None => Err(Error::msg(format!("zona {index}: efeito desconhecido #{slot}"))),
        }
    }

    /// Aplica `l` a uma zona. Com `persist` o fone também grava na flash, para
    /// sobreviver a desligar/ligar; use `false` para prévias.
    pub fn set_light(&self, index: u8, l: &Light, persist: bool) -> Result<()> {
        let z = self.zone(index)?;
        let Some(slot) = z.slot(l.effect) else {
            return Err(Error::msg(format!(
                "a zona {} não suporta o efeito {}",
                z.name(),
                l.effect.label()
            )));
        };
        let mut params = Vec::with_capacity(13);
        params.push(index);
        params.push(slot);
        params.extend_from_slice(&encode_light(l));
        params.push(u8::from(persist));
        self.call(FEAT_LEDS, 3, &params).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hidpp::mock::{device, reply};

    #[test]
    fn parse_color_forms() {
        assert_eq!(parse_color("red").unwrap(), Rgb { r: 255, g: 0, b: 0 });
        assert_eq!(parse_color("Vermelho").unwrap(), Rgb { r: 255, g: 0, b: 0 });
        assert_eq!(parse_color("#ff8800").unwrap(), Rgb { r: 0xFF, g: 0x88, b: 0 });
        assert_eq!(parse_color("ff8800").unwrap(), Rgb { r: 0xFF, g: 0x88, b: 0 });
        assert_eq!(parse_color("#f80").unwrap(), Rgb { r: 0xFF, g: 0x88, b: 0 });
        assert!(parse_color("#12345").is_err());
        assert!(parse_color("zzzzzz").is_err());
        assert!(parse_color("").is_err());
        assert!(parse_color("+12345").is_err());
    }

    #[test]
    fn scale_rounds() {
        let c = Rgb { r: 255, g: 100, b: 1 };
        assert_eq!(c.scale(100), c);
        assert_eq!(c.scale(0), Rgb::default());
        assert_eq!(c.scale(50), Rgb { r: 128, g: 50, b: 1 });
    }

    #[test]
    fn encode_off_is_all_zero() {
        assert_eq!(encode_light(&Light::new(Effect::OFF)), [0u8; 10]);
    }

    #[test]
    fn encode_static_scales_by_brightness() {
        let mut l = Light::new(Effect::STATIC);
        l.color = Rgb { r: 0xFF, g: 0x88, b: 0x00 };
        l.brightness = 40;
        let p = encode_light(&l);
        assert_eq!(&p[..3], &[102, 54, 0]);
        assert_eq!(&p[3..], &[0u8; 7]);
    }

    #[test]
    fn encode_breathe_and_cycle_layout() {
        let mut b = Light::new(Effect::BREATHE);
        b.color = Rgb { r: 1, g: 2, b: 3 };
        b.period_ms = 3000;
        b.brightness = 70;
        assert_eq!(encode_light(&b), [1, 2, 3, 0x0B, 0xB8, 0, 70, 0, 0, 0]);
        let mut c = Light::new(Effect::CYCLE);
        c.period_ms = 8000;
        c.brightness = 90;
        assert_eq!(encode_light(&c), [0, 0, 0, 0, 0, 0x1F, 0x40, 90, 0, 0]);
        // período 0 cai no padrão do efeito
        c.period_ms = 0;
        assert_eq!(&encode_light(&c)[5..7], &[0x27, 0x10]);
    }

    #[test]
    fn decode_round_trips() {
        let mut b = Light::new(Effect::BREATHE);
        b.color = Rgb { r: 9, g: 8, b: 7 };
        b.period_ms = 2500;
        b.brightness = 55;
        let d = decode_light(Effect::BREATHE, &encode_light(&b));
        assert_eq!((d.color, d.period_ms, d.brightness), (b.color, 2500, 55));
        let mut c = Light::new(Effect::CYCLE);
        c.period_ms = 6000;
        c.brightness = 30;
        let d = decode_light(Effect::CYCLE, &encode_light(&c));
        assert_eq!((d.period_ms, d.brightness), (6000, 30));
        // bloco curto devolve padrões, sem pânico
        assert_eq!(decode_light(Effect::STATIC, &[1, 2]).brightness, 100);
    }

    /// Fone simulado com a feature 0x8070 no índice 4 e duas zonas
    /// (faixas e logo), cada uma com os efeitos off/static/cycle/breathe.
    fn fake_headset() -> (Headset, std::rc::Rc<std::cell::RefCell<Vec<Vec<u8>>>>) {
        let effects = [0x0000u16, 0x0001, 0x0003, 0x000A];
        let (dev, written) = device(6, move |req| {
            let (fi, func) = (req[2], req[3] >> 4);
            if fi == 0 {
                // Root: 0x8070 -> índice 4, versão 3
                let id = (u16::from(req[4]) << 8) | u16::from(req[5]);
                return vec![if id == 0x8070 { reply(req, &[4, 0, 3]) } else { reply(req, &[0, 0, 0]) }];
            }
            assert_eq!(fi, 4, "só a feature 0x8070 deveria ser usada");
            let payload: Vec<u8> = match func {
                0 => vec![2, 0, 0, 0x00, 0x01], // 2 zonas, caps = getZoneEffect
                1 => {
                    let z = req[4];
                    let loc: u16 = if z == 0 { 0x0001 } else { 0x0002 };
                    vec![z, (loc >> 8) as u8, loc as u8, effects.len() as u8]
                }
                2 => {
                    let e = effects[req[5] as usize];
                    vec![req[4], req[5], (e >> 8) as u8, e as u8]
                }
                3 => vec![], // setZoneEffect: eco vazio
                _ => vec![],
            };
            vec![reply(req, &payload)]
        });
        (Headset::from_device(dev, 0x0AFE), written)
    }

    #[test]
    fn discovers_zones_and_effects() {
        let (h, _) = fake_headset();
        let zones = h.zones().unwrap();
        assert_eq!(zones.len(), 2);
        assert_eq!(zones[0].id(), "strips");
        assert_eq!(zones[1].id(), "logo");
        assert!(zones[0].supports(Effect::CYCLE));
        assert!(!zones[0].supports(Effect::PULSE));
        assert_eq!(zones[1].slot(Effect::BREATHE), Some(3));
        assert!(h.lights_readable());
    }

    #[test]
    fn lights_off_sends_persist_flag() {
        let (h, written) = fake_headset();
        h.set_light(1, &Light::new(Effect::OFF), true).unwrap();
        let w = written.borrow();
        let sent = w.last().unwrap();
        // [0x11, 0xFF, feature 4, fn 3|swId 6, zona 1, slot 0, 10 bytes zero, persist 1]
        assert_eq!(&sent[..4], &[0x11, 0xFF, 4, 0x36]);
        assert_eq!(sent[4], 1);
        assert_eq!(sent[5], 0);
        assert_eq!(&sent[6..16], &[0u8; 10]);
        assert_eq!(sent[16], 1);
    }

    #[test]
    fn temp_clears_persist_flag() {
        let (h, written) = fake_headset();
        h.set_light(0, &Light::new(Effect::OFF), false).unwrap();
        assert_eq!(written.borrow().last().unwrap()[16], 0);
    }

    #[test]
    fn unsupported_effect_is_rejected_without_writing() {
        let (h, written) = fake_headset();
        let before = written.borrow().len();
        let err = h.set_light(0, &Light::new(Effect::PULSE), true).unwrap_err();
        assert!(err.to_string().contains("não suporta"));
        // descobrir as zonas escreve; a chamada 3 (set) não pode acontecer
        assert!(written.borrow()[before..].iter().all(|m| m[3] >> 4 != 3));
    }

    #[test]
    fn go_reference_vectors() {
        // Breathe logitech-blue, 4 s, 100%: bloco de parâmetros do projeto Go.
        let mut b = Light::new(Effect::BREATHE);
        b.color = Rgb { r: 0x00, g: 0xB6, b: 0xFF };
        assert_eq!(encode_light(&b), [0x00, 0xb6, 0xff, 0x0f, 0xa0, 0x00, 0x64, 0, 0, 0]);
        let mut s = Light::new(Effect::STATIC);
        s.color = Rgb { r: 200, g: 100, b: 0 };
        s.brightness = 50;
        assert_eq!(&encode_light(&s)[..3], &[100, 50, 0]);
    }

    #[test]
    fn saved_lights_round_trip() {
        let lights = vec![
            (0u8, Light { effect: Effect::OFF, color: Rgb::default(), period_ms: 4000, brightness: 100 }),
            (1u8, Light { effect: Effect::BREATHE, color: Rgb { r: 0, g: 0xB6, b: 0xFF }, period_ms: 5000, brightness: 70 }),
        ];
        let text = format_saved(&lights);
        let back = parse_saved(&text);
        assert_eq!(back.len(), 2);
        assert_eq!((back[0].0, back[0].1.effect), (0, Effect::OFF));
        assert_eq!((back[1].1.color, back[1].1.period_ms, back[1].1.brightness), (Rgb { r: 0, g: 0xB6, b: 0xFF }, 5000, 70));
        assert!(parse_saved("lixo\nzone=1 effect=x").is_empty());
    }
}
