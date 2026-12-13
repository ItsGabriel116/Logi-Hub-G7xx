//! Equalizador de 10 bandas do G733 (feature HID++ 0x8310).

use crate::g733::{clamp, Headset, FEAT_EQ};
use crate::hidpp::{Error, Result};

/// Modos do primeiro byte de setEQ, na ordem de tentativa (0x02 é o do protocolo original).
const EQ_WRITE_MODES: [u8; 3] = [0x02, 0x00, 0x01];

/// Modos testados por `logihub eq diagnose` (os de `EQ_WRITE_MODES` e mais alguns).
const EQ_PROBE_MODES: [u8; 5] = [0x02, 0x00, 0x01, 0x03, 0x04];

/// Descreve as bandas do equalizador (getInfo + getFrequencies).
#[derive(Clone, Debug)]
pub struct EqInfo {
    /// Frequência central de cada banda, em Hz.
    pub bands: Vec<i32>,
    /// dB
    pub min: i32,
    /// dB
    pub max: i32,
}

/// Formata a frequência de forma compacta (32, 125, 1k, 16k).
pub fn band_label(hz: i32) -> String {
    if hz >= 1000 {
        if hz % 1000 == 0 {
            format!("{}k", hz / 1000)
        } else {
            format!("{:.1}k", f64::from(hz) / 1000.0)
        }
    } else {
        hz.to_string()
    }
}

fn parse_eq_info(r: &[u8]) -> EqInfo {
    if r.len() < 5 {
        return EqInfo { bands: Vec::new(), min: -12, max: 12 };
    }
    let rng = i32::from(r[1]);
    let (mut lo, mut hi) = (i32::from(r[3] as i8), i32::from(r[4] as i8));
    if lo == 0 {
        lo = -rng;
    }
    if hi == 0 {
        hi = rng;
    }
    EqInfo { bands: Vec::new(), min: lo, max: hi }
}

/// Lê até 7 valores de Hz (big-endian) depois do byte de início.
fn parse_eq_frequencies(f: &[u8], remaining: usize) -> Vec<i32> {
    let mut out = Vec::new();
    for b in 0..7usize.min(remaining) {
        let i = 1 + 2 * b;
        if i + 1 >= f.len() {
            break;
        }
        out.push((i32::from(f[i]) << 8) | i32::from(f[i + 1]));
    }
    out
}

impl Headset {
    pub fn eq_info(&self) -> Result<EqInfo> {
        if let Some(i) = self.eq_info.borrow().as_ref() {
            return Ok(i.clone());
        }
        let r = self.call(FEAT_EQ, 0, &[])?;
        let mut info = parse_eq_info(&r);
        let count = r[0] as usize;
        let mut start = 0;
        while start < count {
            let f = self.call(FEAT_EQ, 1, &[start as u8])?;
            info.bands.extend(parse_eq_frequencies(&f, count - start));
            start += 7;
        }
        if info.bands.is_empty() || info.bands.len() > 15 {
            return Err(Error::msg(format!("o equalizador reporta {} bandas", info.bands.len())));
        }
        *self.eq_info.borrow_mut() = Some(info.clone());
        Ok(info)
    }

    /// Ganho atual de cada banda, em dB.
    pub fn eq(&self) -> Result<Vec<i32>> {
        let info = self.eq_info()?;
        let r = self.call(FEAT_EQ, 2, &[0x00])?;
        Ok((0..info.bands.len()).map(|i| i32::from(r[i] as i8)).collect())
    }

    /// Diagnóstico: regrava `gains` com cada modo de `EQ_PROBE_MODES`, sem parar no primeiro que servir.
    pub fn eq_write_probe(&self, gains: &[i32]) -> Result<Vec<(u8, Result<()>)>> {
        let info = self.eq_info()?;
        let data: Vec<u8> = gains.iter().map(|g| clamp(*g, info.min, info.max) as i8 as u8).collect();
        Ok(EQ_PROBE_MODES
            .iter()
            .map(|&mode| {
                let mut params = Vec::with_capacity(1 + data.len());
                params.push(mode);
                params.extend_from_slice(&data);
                (mode, self.call(FEAT_EQ, 3, &params).map(|_| ()))
            })
            .collect())
    }

    /// Grava o ganho de todas as bandas em dB (limitado à faixa do aparelho).
    pub fn set_eq(&self, gains: &[i32]) -> Result<()> {
        let info = self.eq_info()?;
        if gains.len() != info.bands.len() {
            return Err(Error::msg(format!(
                "o equalizador precisa de {} ganhos, recebeu {}",
                info.bands.len(),
                gains.len()
            )));
        }
        let data: Vec<u8> = gains.iter().map(|g| clamp(*g, info.min, info.max) as i8 as u8).collect();
        // O primeiro byte de setEQ é um modo de gravação. Alguns firmwares recusam o modo
        // padrão (0x02) com InvalidArgument; nesse caso tenta os outros e, se nenhum servir,
        // devolve o erro do primeiro, que é o do protocolo documentado.
        let mut first_err: Option<Error> = None;
        for mode in EQ_WRITE_MODES {
            let mut params = Vec::with_capacity(1 + data.len());
            params.push(mode);
            params.extend_from_slice(&data);
            match self.call(FEAT_EQ, 3, &params) {
                Ok(_) => return Ok(()),
                Err(e @ Error::Device { code: 0x02, .. }) => {
                    first_err.get_or_insert(e);
                }
                Err(e) => return Err(e),
            }
        }
        Err(first_err.unwrap_or_else(|| Error::msg("o equalizador recusou a gravação")))
    }
}

/// Curva nomeada de 10 bandas; `gains` adapta para outra quantidade de bandas.
pub struct EqPreset {
    pub name: &'static str,
    /// Nome em inglês, aceito também na busca.
    pub name_en: &'static str,
    pub curve: [i32; 10],
}

impl EqPreset {
    pub fn gains(&self, bands: usize) -> Vec<i32> {
        (0..bands).map(|i| self.curve[i * self.curve.len() / bands]).collect()
    }
}

pub const EQ_PRESETS: [EqPreset; 8] = [
    EqPreset { name: "Plano", name_en: "Flat", curve: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0] },
    EqPreset { name: "Graves reforçados", name_en: "Bass Boost", curve: [7, 6, 4, 2, 0, 0, 0, 0, 0, 0] },
    EqPreset { name: "Em V", name_en: "V-Shape", curve: [5, 4, 2, 0, -2, -2, 0, 2, 4, 5] },
    EqPreset { name: "Voz / Podcast", name_en: "Voice / Podcast", curve: [-3, -2, 0, 1, 3, 4, 4, 2, 0, -1] },
    EqPreset { name: "FPS / Passos", name_en: "FPS / Footsteps", curve: [-4, -3, -2, -1, 0, 2, 4, 5, 4, 2] },
    EqPreset { name: "Agudos reforçados", name_en: "Treble Boost", curve: [0, 0, 0, 0, 0, 1, 2, 4, 5, 6] },
    EqPreset { name: "Cinema", name_en: "Cinema", curve: [5, 4, 2, 0, -1, 0, 1, 2, 3, 3] },
    EqPreset { name: "Música quente", name_en: "Warm Music", curve: [3, 3, 2, 1, 0, -1, -1, 0, 1, 1] },
];

/// Acha um preset por trecho do nome, em português ou inglês.
pub fn find_preset(name: &str) -> Option<&'static EqPreset> {
    let name = name.trim().to_lowercase();
    if name.is_empty() {
        return None;
    }
    EQ_PRESETS
        .iter()
        .find(|p| p.name.to_lowercase().contains(&name) || p.name_en.to_lowercase().contains(&name))
}

/// Índice do preset igual a `gains`, se houver.
pub fn match_preset(gains: &[i32]) -> Option<usize> {
    EQ_PRESETS.iter().position(|p| p.gains(gains.len()) == gains)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hidpp::mock::{device, reply};

    #[test]
    fn labels() {
        assert_eq!(band_label(32), "32");
        assert_eq!(band_label(1000), "1k");
        assert_eq!(band_label(16000), "16k");
        assert_eq!(band_label(1500), "1.5k");
    }

    #[test]
    fn info_range_falls_back_to_rng() {
        let i = parse_eq_info(&[10, 12, 0, 0, 0]);
        assert_eq!((i.min, i.max), (-12, 12));
        let i = parse_eq_info(&[10, 12, 0, 0xF4, 0x0A]); // -12 .. +10
        assert_eq!((i.min, i.max), (-12, 10));
    }

    #[test]
    fn frequencies_big_endian() {
        let f = [0, 0, 32, 0, 64, 0, 125];
        assert_eq!(parse_eq_frequencies(&f, 7), vec![32, 64, 125]);
        assert_eq!(parse_eq_frequencies(&f, 2), vec![32, 64]);
    }

    #[test]
    fn presets_adapt_and_match() {
        assert_eq!(EQ_PRESETS[1].gains(10), vec![7, 6, 4, 2, 0, 0, 0, 0, 0, 0]);
        assert_eq!(EQ_PRESETS[1].gains(5).len(), 5);
        assert_eq!(match_preset(&[0; 10]), Some(0));
        assert_eq!(match_preset(&[1; 10]), None);
        assert_eq!(find_preset("bass").unwrap().name_en, "Bass Boost");
        assert_eq!(find_preset("graves").unwrap().name_en, "Bass Boost");
        assert_eq!(find_preset("fps").unwrap().name_en, "FPS / Footsteps");
        assert!(find_preset("").is_none());
        assert!(find_preset("xyz").is_none());
    }

    #[test]
    fn set_eq_encodes_signed_and_clamps() {
        let freqs: [u16; 10] = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
        let (dev, written) = device(2, move |req| {
            let (fi, func) = (req[2], req[3] >> 4);
            if fi == 0 {
                let id = (u16::from(req[4]) << 8) | u16::from(req[5]);
                return vec![if id == 0x8310 { reply(req, &[5, 0, 1]) } else { reply(req, &[0, 0, 0]) }];
            }
            let payload: Vec<u8> = match func {
                0 => vec![10, 12, 0, 0, 0],
                1 => {
                    let start = req[4] as usize;
                    let mut p = vec![start as u8];
                    for f in freqs.iter().skip(start).take(7) {
                        p.extend_from_slice(&f.to_be_bytes());
                    }
                    p
                }
                _ => vec![],
            };
            vec![reply(req, &payload)]
        });
        let h = Headset::from_device(dev, 0x0AFE);
        let info = h.eq_info().unwrap();
        assert_eq!(info.bands, freqs.iter().map(|f| i32::from(*f)).collect::<Vec<_>>());
        assert!(h.set_eq(&[0; 9]).is_err());
        h.set_eq(&[-3, 0, 5, 99, -99, 0, 0, 0, 0, 1]).unwrap();
        let w = written.borrow();
        let sent = w.last().unwrap();
        assert_eq!(sent[3] >> 4, 3);
        assert_eq!(sent[4], 0x02);
        assert_eq!(&sent[5..15], &[0xFD, 0, 5, 12, 0xF4, 0, 0, 0, 0, 1]);
    }

    #[test]
    fn set_eq_falls_back_when_mode_is_rejected() {
        let freqs: [u16; 10] = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
        let (dev, written) = device(2, move |req| {
            let (fi, func) = (req[2], req[3] >> 4);
            if fi == 0 {
                let id = (u16::from(req[4]) << 8) | u16::from(req[5]);
                return vec![if id == 0x8310 { reply(req, &[5, 0, 1]) } else { reply(req, &[0, 0, 0]) }];
            }
            if func == 3 && req[4] == 0x02 {
                let mut e = vec![0u8; crate::hidpp::LONG_LEN];
                e[0] = req[0];
                e[1] = req[1];
                e[2] = 0xFF;
                e[3] = req[2];
                e[4] = req[3];
                e[5] = 0x02; // InvalidArgument
                return vec![e];
            }
            let payload: Vec<u8> = match func {
                0 => vec![10, 12, 0, 0, 0],
                1 => {
                    let start = req[4] as usize;
                    let mut p = vec![start as u8];
                    for f in freqs.iter().skip(start).take(7) {
                        p.extend_from_slice(&f.to_be_bytes());
                    }
                    p
                }
                _ => vec![],
            };
            vec![reply(req, &payload)]
        });
        let h = Headset::from_device(dev, 0x0AFE);
        h.set_eq(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]).unwrap();
        let w = written.borrow();
        let sent = w.last().unwrap();
        assert_eq!(sent[3] >> 4, 3);
        assert_eq!(sent[4], 0x00);
        assert_eq!(&sent[5..15], &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    }

    #[test]
    fn probe_reports_each_mode() {
        let freqs: [u16; 10] = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
        let (dev, written) = device(2, move |req| {
            let (fi, func) = (req[2], req[3] >> 4);
            if fi == 0 {
                let id = (u16::from(req[4]) << 8) | u16::from(req[5]);
                return vec![if id == 0x8310 { reply(req, &[5, 0, 1]) } else { reply(req, &[0, 0, 0]) }];
            }
            if func == 3 && req[4] == 0x02 {
                let mut e = vec![0u8; crate::hidpp::LONG_LEN];
                e[0] = req[0];
                e[1] = req[1];
                e[2] = 0xFF;
                e[3] = req[2];
                e[4] = req[3];
                e[5] = 0x02; // InvalidArgument
                return vec![e];
            }
            let payload: Vec<u8> = match func {
                0 => vec![10, 12, 0, 0, 0],
                1 => {
                    let start = req[4] as usize;
                    let mut p = vec![start as u8];
                    for f in freqs.iter().skip(start).take(7) {
                        p.extend_from_slice(&f.to_be_bytes());
                    }
                    p
                }
                _ => vec![],
            };
            vec![reply(req, &payload)]
        });
        let h = Headset::from_device(dev, 0x0AFE);
        let results = h.eq_write_probe(&[0; 10]).unwrap();
        let modes: Vec<u8> = results.iter().map(|(m, _)| *m).collect();
        assert_eq!(modes, EQ_PROBE_MODES);
        assert!(results[0].1.is_err(), "o modo 0x02 foi recusado");
        assert!(results[1..].iter().all(|(_, r)| r.is_ok()));
        assert_eq!(written.borrow().iter().filter(|w| w[3] >> 4 == 3).count(), EQ_PROBE_MODES.len());
    }

    #[test]
    fn go_reference_vectors() {
        let info = parse_eq_info(&[0x0a, 0x0c, 0x01, 0x00, 0x00]);
        assert_eq!((info.min, info.max), (-12, 12));
        let first = parse_eq_frequencies(
            &[0x00, 0x00, 0x20, 0x00, 0x40, 0x00, 0x7d, 0x00, 0xfa, 0x01, 0xf4, 0x03, 0xe8, 0x07, 0xd0, 0x00],
            10,
        );
        let second = parse_eq_frequencies(&[0x07, 0x0f, 0xa0, 0x1f, 0x40, 0x3e, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0], 3);
        let got: Vec<i32> = first.into_iter().chain(second).collect();
        assert_eq!(got, vec![32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000]);
        for p in EQ_PRESETS.iter() {
            assert!(p.curve.iter().all(|g| (-12..=12).contains(g)), "{}", p.name_en);
        }
    }
}
