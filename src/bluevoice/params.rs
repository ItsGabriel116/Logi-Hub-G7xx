//! Parâmetros e presets do Blue VO!CE.
//!
//! Os nomes são os do próprio APO da Logitech (`logi_audio_dts_studio_capture_apo.dll`,
//! DSP "MicOpt"), os mesmos que o LGHub para Linux usa. A tabela abaixo segue a ordem em que o
//! APO aplica os seus valores padrão. Ordem de processamento do áudio:
//! dpop → nr → exp → veq → des → comp → lim.
//!
//! Os valores guardados em [`Params`] estão na unidade do APO (ganhos em escala **linear**).
//! Para a linha de comando, [`Params::set_ui`] aceita as unidades da interface do G HUB
//! (dB nos ganhos, Hz, ms, ...).

use std::collections::BTreeMap;

/// Nível de saída mestre ("Nível de saída mestre" no G HUB).
pub const VOLUME: &str = "micopt.volume";

/// Uma entrada da tabela de parâmetros.
pub struct Param {
    /// Nome no APO.
    pub name: &'static str,
    /// Valor padrão do APO (unidade do APO).
    pub default: f32,
    /// Faixa aceita, na unidade da interface (dB nos ganhos lineares).
    pub range: Option<(f32, f32)>,
    /// Unidade mostrada ao usuário.
    pub unit: &'static str,
    /// Ganho linear no APO, mostrado em dB.
    pub linear: bool,
}

const fn p(name: &'static str, default: f32, lo: f32, hi: f32, unit: &'static str) -> Param {
    Param { name, default, range: Some((lo, hi)), unit, linear: false }
}

const fn gain(name: &'static str, lo: f32, hi: f32) -> Param {
    Param { name, default: 1.0, range: Some((lo, hi)), unit: "dB", linear: true }
}

const fn on(name: &'static str, default: f32) -> Param {
    Param { name, default, range: Some((0.0, 1.0)), unit: "", linear: false }
}

const fn free(name: &'static str, default: f32) -> Param {
    Param { name, default, range: None, unit: "", linear: false }
}

/// Todos os parâmetros do APO, na ordem dos padrões do APO. As faixas são as dos controles do
/// LGHub (cobrem todos os presets do G HUB).
pub const PARAMS: &[Param] = &[
    on("micopt.enable", 1.0),
    free("micopt.balance", 0.0),
    gain(VOLUME, -30.0, 0.0),
    // de-popper (passa-altas)
    on("dpop.enable", 0.0),
    p("dpop.freq", 80.0, 20.0, 300.0, "Hz"),
    // redução de ruído
    on("nr.enable", 0.0),
    p("nr.release", 75.0, 10.0, 1000.0, "ms"),
    p("nr.sensitivity", 25.0, 0.0, 30.0, ""),
    p("nr.bias", 2.5, 0.0, 10.0, ""),
    p("nr.attenuation_max", -20.0, -30.0, 0.0, "dB"),
    // expansor / gate
    on("exp.enable", 0.0),
    p("exp.attack", 5.0, 0.1, 100.0, "ms"),
    p("exp.release", 250.0, 10.0, 2000.0, "ms"),
    p("exp.hysteresis", 5.0, 0.0, 200.0, "ms"),
    p("exp.ratio", 2.0, 1.0, 20.0, ":1"),
    p("exp.thresh", -48.0, -80.0, 0.0, "dB"),
    on("exp.thresh_auto_enable", 0.0),
    free("exp.thresh_auto_sense", 20.0),
    p("exp.attenuation_max", -20.0, -60.0, 0.0, "dB"),
    // equalizador de voz (3 bandas; ganhos lineares)
    on("veq.enable", 0.0),
    gain("veq.low_gain", -15.0, 15.0),
    p("veq.low_freq", 250.0, 40.0, 600.0, "Hz"),
    p("veq.low_width", 1.0, 0.1, 8.0, ""),
    gain("veq.mid_gain", -15.0, 15.0),
    p("veq.mid_freq", 3000.0, 200.0, 4000.0, "Hz"),
    p("veq.mid_width", 4.0, 0.1, 8.0, ""),
    gain("veq.high_gain", -15.0, 15.0),
    p("veq.high_freq", 8000.0, 1500.0, 12000.0, "Hz"),
    p("veq.high_width", 1.0, 0.1, 8.0, ""),
    // de-esser
    on("des.enable", 0.0),
    p("des.attack", 5.0, 0.1, 100.0, "ms"),
    p("des.release", 250.0, 10.0, 1000.0, "ms"),
    p("des.ratio", 4.0, 1.0, 20.0, ":1"),
    p("des.thresh", 0.0, -30.0, 10.0, "dB"),
    p("des.freq", 8000.0, 2000.0, 12000.0, "Hz"),
    // compressor
    on("comp.enable", 0.0),
    p("comp.attack", 5.0, 0.1, 200.0, "ms"),
    p("comp.release", 250.0, 10.0, 2000.0, "ms"),
    p("comp.ratio", 4.0, 1.0, 30.0, ":1"),
    p("comp.thresh", -20.0, -60.0, 0.0, "dB"),
    gain("comp.makeup", 0.0, 20.0),
    // limitador (sempre ativo, sem chave)
    gain("lim.boost", -20.0, 24.0),
    p("lim.attack", 5.0, 0.1, 100.0, "ms"),
    p("lim.release", 250.0, 10.0, 1000.0, "ms"),
];

/// Existe, mas o APO não usa neste modo (medidores); aceito e ignorado.
const IGNORED: &[&str] = &["micopt.meter_enable"];

/// Não são enviados ao DSP (o APO também ignora o balanço em stream mono).
pub const NOT_SENT: &[&str] = &["micopt.meter_enable", "micopt.balance"];

pub fn find(name: &str) -> Option<&'static Param> {
    PARAMS.iter().find(|p| p.name == name)
}

pub fn is_integer(name: &str) -> bool {
    // O G HUB guarda as chaves ".enable" como inteiros (VT_I4); o resto é float.
    name.ends_with(".enable")
}

pub fn db_to_linear(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn linear_to_db(lin: f32) -> f32 {
    if lin > 0.0 {
        20.0 * lin.log10()
    } else {
        -60.0
    }
}

/// Conjunto completo de parâmetros (começa nos padrões do APO).
#[derive(Clone, Debug, PartialEq)]
pub struct Params(BTreeMap<String, f32>);

impl Default for Params {
    fn default() -> Self {
        Params(PARAMS.iter().map(|p| (p.name.to_string(), p.default)).collect())
    }
}

impl Params {
    pub fn get(&self, name: &str) -> Option<f32> {
        self.0.get(name).copied()
    }

    /// Ordem alfabética, a mesma do arquivo de parâmetros do LGHub.
    pub fn iter(&self) -> impl Iterator<Item = (&str, f32)> {
        self.0.iter().map(|(k, v)| (k.as_str(), *v))
    }

    /// Grava um valor na unidade do APO (ganhos lineares). Recusa nomes desconhecidos e valores
    /// não finitos.
    pub fn set(&mut self, name: &str, value: f32) -> Result<(), String> {
        if find(name).is_none() && !IGNORED.contains(&name) {
            return Err(format!("parâmetro desconhecido: {name:?} (veja \"logihub voice params\")"));
        }
        if !value.is_finite() {
            return Err(format!("{name}: valor inválido"));
        }
        self.0.insert(name.to_string(), value);
        Ok(())
    }

    /// Grava um valor na unidade da interface (dB nos ganhos). Fora da faixa dá erro.
    pub fn set_ui(&mut self, name: &str, value: f32) -> Result<(), String> {
        let def = find(name).ok_or_else(|| format!("parâmetro desconhecido: {name:?} (veja \"logihub voice params\")"))?;
        if !value.is_finite() {
            return Err(format!("{name}: valor inválido"));
        }
        if let Some((lo, hi)) = def.range {
            if value < lo || value > hi {
                return Err(format!("{name}: {value} fora da faixa ({lo} a {hi} {})", def.unit));
            }
        }
        self.set(name, if def.linear { db_to_linear(value) } else { value })
    }

    /// Valor na unidade da interface.
    pub fn ui(&self, name: &str) -> Option<f32> {
        let v = self.get(name)?;
        Some(if find(name).is_some_and(|d| d.linear) { linear_to_db(v) } else { v })
    }

    pub fn enabled(&self) -> bool {
        self.get("micopt.enable") != Some(0.0)
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.0.insert("micopt.enable".into(), if on { 1.0 } else { 0.0 });
    }

    /// Lê o formato "nome valor" (uma por linha; `#` comenta). Linhas inválidas e nomes
    /// desconhecidos são ignorados e valores fora da faixa são limitados, para que um arquivo
    /// editado à mão nunca derrube o áudio. Faltando algo, vale o padrão do APO.
    pub fn parse(text: &str) -> Params {
        let mut out = Params::default();
        for line in text.lines() {
            let mut it = line.split_whitespace();
            let (Some(name), Some(val), None) = (it.next(), it.next(), it.next()) else { continue };
            if name.starts_with('#') {
                continue;
            }
            let Ok(v) = val.parse::<f32>() else { continue };
            let Some(def) = find(name) else { continue };
            if !v.is_finite() {
                continue;
            }
            let v = match def.range {
                Some((lo, hi)) => {
                    let (lo, hi) = if def.linear { (db_to_linear(lo), db_to_linear(hi)) } else { (lo, hi) };
                    v.clamp(lo, hi)
                }
                None => v,
            };
            out.0.insert(name.to_string(), v);
        }
        out
    }

    /// Formato "nome valor" (compatível com o arquivo de parâmetros do LGHub).
    pub fn to_text(&self) -> String {
        self.0.iter().map(|(k, v)| format!("{k} {v}\n")).collect()
    }
}

// --- presets ------------------------------------------------------------------------

/// Preset embutido; os valores estão na unidade da interface (dB nos ganhos).
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub values: &'static [(&'static str, f32)],
}

pub const PRESETS: &[Preset] = &[
    Preset {
        id: "neutro",
        name: "Neutro",
        about: "Tudo desligado: a voz passa sem processamento.",
        values: &[],
    },
    Preset {
        id: "voz-perfecta-2021-aa",
        name: "Voz Perfecta 2021 - AA",
        about: "Lido de uma captura do G HUB: os ganhos do equalizador são aproximados \
                (graves +11 dB, agudos +8 dB). Confira de ouvido e ajuste com \"voice set\".",
        values: &[
            ("dpop.enable", 1.0),
            ("dpop.freq", 90.0),
            ("nr.enable", 1.0),
            ("nr.attenuation_max", -25.0),
            ("exp.enable", 1.0),
            ("exp.thresh", -35.0),
            ("veq.enable", 1.0),
            ("veq.low_freq", 220.0),
            ("veq.low_gain", 11.0),
            ("veq.mid_freq", 600.0),
            ("veq.mid_gain", 0.0),
            ("veq.high_freq", 5000.0),
            ("veq.high_gain", 8.0),
            ("des.enable", 1.0),
            ("des.ratio", 10.0),
            ("comp.enable", 1.0),
            ("comp.thresh", -20.0),
            ("lim.boost", -2.0),
        ],
    },
];

pub fn find_preset(query: &str) -> Option<&'static Preset> {
    let q = query.trim().to_lowercase();
    PRESETS
        .iter()
        .find(|p| p.id == q)
        .or_else(|| PRESETS.iter().find(|p| p.id.contains(&q) || p.name.to_lowercase().contains(&q)))
}

impl Preset {
    /// Padrões do APO + os valores do preset (mantém só `micopt.enable` do estado atual).
    pub fn params(&self, keep_enabled: bool) -> Params {
        let mut p = Params::default();
        for (name, v) in self.values {
            p.set_ui(name, *v).expect("preset embutido válido");
        }
        p.set_enabled(keep_enabled);
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_unique_names_and_sane_defaults() {
        let mut names: Vec<&str> = PARAMS.iter().map(|p| p.name).collect();
        let n = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), n, "nomes repetidos");
        assert_eq!(n, 44);
        for p in PARAMS {
            if let Some((lo, hi)) = p.range {
                let ui = if p.linear { linear_to_db(p.default) } else { p.default };
                assert!(lo <= hi, "{}", p.name);
                // os padrões do APO ficam dentro das faixas da interface
                assert!(ui >= lo - 1e-3 && ui <= hi + 1e-3, "{} padrão {ui} fora de {lo}..{hi}", p.name);
            }
        }
    }

    #[test]
    fn defaults_match_the_apo() {
        let d = Params::default();
        assert_eq!(d.get("micopt.enable"), Some(1.0));
        assert_eq!(d.get("dpop.freq"), Some(80.0));
        assert_eq!(d.get("nr.bias"), Some(2.5));
        assert_eq!(d.get("veq.mid_freq"), Some(3000.0));
        assert_eq!(d.get("comp.thresh"), Some(-20.0));
        assert_eq!(d.get("lim.boost"), Some(1.0));
    }

    #[test]
    fn db_conversion() {
        assert!((db_to_linear(0.0) - 1.0).abs() < 1e-6);
        assert!((db_to_linear(6.0) - 1.9953).abs() < 1e-3);
        assert!((db_to_linear(-20.0) - 0.1).abs() < 1e-6);
        assert!((linear_to_db(db_to_linear(-2.0)) + 2.0).abs() < 1e-4);
        assert_eq!(linear_to_db(0.0), -60.0);
    }

    #[test]
    fn set_ui_converts_gains_and_checks_range() {
        let mut p = Params::default();
        p.set_ui("lim.boost", -2.0).unwrap();
        assert!((p.get("lim.boost").unwrap() - 0.794_328).abs() < 1e-5);
        assert!((p.ui("lim.boost").unwrap() + 2.0).abs() < 1e-3);
        p.set_ui("dpop.freq", 90.0).unwrap();
        assert_eq!(p.get("dpop.freq"), Some(90.0));
        assert!(p.set_ui("dpop.freq", 5000.0).unwrap_err().contains("fora da faixa"));
        assert!(p.set_ui("nope.x", 1.0).unwrap_err().contains("desconhecido"));
        assert!(p.set_ui("dpop.freq", f32::NAN).is_err());
        assert!(p.set("comp.thresh", f32::INFINITY).is_err());
    }

    #[test]
    fn text_round_trip() {
        let mut p = Params::default();
        p.set_ui("veq.low_gain", 11.0).unwrap();
        p.set_ui("exp.thresh", -35.0).unwrap();
        p.set_enabled(false);
        let back = Params::parse(&p.to_text());
        assert_eq!(back, p);
        // formato do LGHub: "nome valor", em ordem alfabética
        let text = p.to_text();
        let first = text.lines().next().unwrap();
        assert!(first.starts_with("comp.attack "), "{first}");
        assert!(text.contains("micopt.enable 0\n"));
    }

    #[test]
    fn parse_is_forgiving() {
        let p = Params::parse(
            "# comentário\n\nlixo\ndpop.freq abc\ndpop.freq 9999\nnr.bias 4.5\nfoo.bar 1\ncomp.ratio 8 extra\nlim.boost 100\n",
        );
        assert_eq!(p.get("dpop.freq"), Some(300.0), "limitado à faixa");
        assert_eq!(p.get("nr.bias"), Some(4.5));
        assert_eq!(p.get("comp.ratio"), Some(4.0), "linha com campo a mais é ignorada");
        assert!(p.get("foo.bar").is_none());
        assert!((p.get("lim.boost").unwrap() - db_to_linear(24.0)).abs() < 1e-3, "ganho limitado em +24 dB");
    }

    #[test]
    fn presets_are_valid_and_findable() {
        for pr in PRESETS {
            let p = pr.params(true); // não pode dar panic
            assert!(p.enabled());
        }
        assert_eq!(find_preset("voz perfecta").unwrap().id, "voz-perfecta-2021-aa");
        assert!(find_preset("inexistente").is_none());
        assert_eq!(find_preset("perfecta").unwrap().id, "voz-perfecta-2021-aa");
        assert_eq!(find_preset("Voz Perfecta 2021").unwrap().id, "voz-perfecta-2021-aa");
        assert_eq!(find_preset("neutro").unwrap().id, "neutro");
        let vp = find_preset("perfecta").unwrap().params(true);
        assert_eq!(vp.get("dpop.freq"), Some(90.0));
        assert_eq!(vp.get("exp.thresh"), Some(-35.0));
        assert_eq!(vp.get("veq.high_freq"), Some(5000.0));
        assert_eq!(vp.get("des.ratio"), Some(10.0));
        assert!((vp.get("lim.boost").unwrap() - 0.794_328).abs() < 1e-5);
        // o resto continua nos padrões do APO
        assert_eq!(vp.get("des.freq"), Some(8000.0));
        // desligado por fora do preset
        assert!(!find_preset("neutro").unwrap().params(false).enabled());
    }
}
