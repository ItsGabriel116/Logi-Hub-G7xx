//! Subcomandos `logihub mouse ...` (alias `g703`): status, DPI, taxa, bateria, monitor com aviso
//! de troca de DPI e início com o Windows.

use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime};

use crate::hidpp::{Error, Result};
use crate::lights::parse_color;
use crate::mouse::{button_name, feature_name, Action, Led, BUTTON_SLOTS, PRESETS, Mouse, DPI_SLOTS, LED_BREATHING, LED_CYCLE, LED_FIXED, LED_SLOTS, LED_ZONES};
use crate::toast::{self, Notifier};

const INSTANCE: &str = "logihub-mouse";
const POLL: Duration = Duration::from_secs(2);
const SLEEP_GAP: Duration = Duration::from_secs(10);
/// Mesmo DPI avisado de novo dentro deste prazo é ignorado (evento + leitura periódica).
const DEDUPE: Duration = Duration::from_secs(3);

pub const USAGE: &str = "  logihub mouse [status] [--json]  G703: conexão, DPI, níveis, taxa e bateria
  logihub mouse dpi [valor]        lê ou define o DPI ao vivo (avisa na tela como o G HUB)
  logihub mouse levels [d1,d2,d3,d4,d5] [--default N] [--shift N]
                                níveis de DPI do botão (0 = nível desligado), gravados no mouse
  logihub mouse led [off | static <cor> | breathe <cor> | cycle]
                 [--zone principal|logo|todas] [--brightness 1-100] [--period ms]
                                LED gravado no perfil (off apaga tudo)
  logihub mouse buttons            lista o que cada botão faz (normal e G-Shift) e as ações possíveis
  logihub mouse button <n> <ação> [--shift]
                                muda um botão (ou vários: n=ação n:shift=ação); ação: left, right, dpi-up, vol-up, disabled, key:ctrl+c ...
  logihub mouse restore            devolve as cópias de segurança feitas antes da 1ª gravação
  (gravar níveis/LED/restore só funciona com o mouse no CABO; --dry-run mostra o que mudaria)
  logihub mouse rate [hz]          lê ou define a taxa de relatório
  logihub mouse battery            bateria
  logihub mouse info               firmware/features HID++ (para diagnóstico)
  logihub mouse raw <feature> <fn> [bytes...]
  logihub mouse toast [dpi]        testa o aviso do Windows sem precisar do mouse
  logihub mouse watch [--background] | watch stop | watch autostart
                                avisa cada troca de DPI (botão do mouse ou programa)
  logihub mouse install [--no-start] | uninstall
                                liga/desliga o monitor junto com o Windows
";

fn pid_path() -> std::path::PathBuf {
    crate::voice::config_dir().join("mouse-watch.pid")
}

fn explain(e: &Error) -> String {
    match e {
        Error::NotFound => "G703 não encontrado — ligue o mouse (receptor LIGHTSPEED ou cabo) e feche o G HUB, que pode segurar o dispositivo".into(),
        Error::Timeout => "o mouse não respondeu — está acordado? mexa o mouse e tente de novo".into(),
        other => other.to_string(),
    }
}

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn opt<T: ToString>(v: Option<T>) -> String {
    v.map_or("null".into(), |x| x.to_string())
}

/// Ponto de entrada: `rest` são os argumentos depois de `mouse`.
pub fn run(rest: &[String]) -> i32 {
    let sub = rest.first().map(|s| s.to_lowercase()).unwrap_or_else(|| "status".into());
    let args: Vec<String> = rest.iter().skip(1).cloned().collect();
    match sub.as_str() {
        "watch" | "vigiar" => return watch_command(&args),
        "install" | "instalar" => return finish(install(args.iter().any(|a| a == "--no-start"))),
        "uninstall" | "desinstalar" => return finish(uninstall()),
        "toast" => {
            let dpi = args.first().and_then(|a| a.parse::<u16>().ok()).unwrap_or(20000);
            let mut n = Notifier::new();
            n.show("G703", &toast::dpi_text(dpi));
            n.finish();
            return 0;
        }
        "status" | "estado" | "levels" | "niveis" | "níveis" | "led" | "buttons" | "botoes" | "botões" | "button" | "botao" | "botão" | "restore" | "dpi" | "rate" | "taxa" | "battery" | "bateria" | "info" | "raw" => {}
        // `logihub mouse --json` = status --json
        s if s.starts_with("--") => {
            let mut all = vec!["status".to_string()];
            all.extend(rest.iter().cloned());
            return run(&all);
        }
        other => {
            eprintln!("logihub: subcomando de mouse desconhecido {other:?} (veja logihub help)");
            return 2;
        }
    }
    let mut m = match Mouse::open() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("logihub: {}", explain(&e));
            return 1;
        }
    };
    m.allow_wireless = args.iter().any(|a| a == "--allow-wireless");
    let result = match sub.as_str() {
        "dpi" => dpi(&m, &args),
        "rate" | "taxa" => rate(&m, &args),
        "levels" | "niveis" | "níveis" => levels(&m, &args),
        "led" => led(&m, &args),
        "buttons" | "botoes" | "botões" => buttons(&m),
        "button" | "botao" | "botão" => button(&m, &args),
        "restore" => m.restore_backups().and_then(|n| {
            println!("{n} setor(es) regravado(s)");
            m.active_profile().and_then(|p| m.set_active_profile(p))
        }),
        "battery" | "bateria" => m.battery().map(|b| println!("{}", b.text())),
        "info" => info(&m),
        "raw" => raw(&m, &args),
        _ => status(&m, args.iter().any(|a| a == "--json")),
    };
    finish(result)
}

fn finish(r: Result<()>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("logihub: {}", explain(&e));
            1
        }
    }
}

fn status(m: &Mouse, json: bool) -> Result<()> {
    let range = m.dpi_range().ok();
    let dpi = m.dpi().ok();
    let onboard = m.onboard().ok();
    let rate = m.report_rate().ok();
    let rates = m.report_rates().unwrap_or_default();
    let battery = m.battery().ok();
    if json {
        let levels: Vec<String> = onboard
            .as_ref()
            .map(|o| o.levels.iter().map(|l| l.to_string()).collect())
            .unwrap_or_default();
        let mut buttons_json: Vec<String> = Vec::new();
        let (default_slot, shift_slot, leds) = match m.load_profiles() {
            Ok(ps) => match ps.iter().find(|p| Some(p.number) == onboard.as_ref().map(|o| o.profile)) {
                Some(p) => {
                    let count = m.description().map(|d| d.buttons).unwrap_or(0).clamp(0, BUTTON_SLOTS);
                    buttons_json = (0..count).map(|i| button_json(i, &p.button(i, false), &p.button(i, true))).collect();
                    (
                    Some(p.default_slot() + 1),
                    Some(p.shift_slot() + 1),
                    (0..LED_SLOTS)
                        .map(|i| {
                            let l = p.led(i);
                            let (r, g, b) = l.color();
                            format!(
                                "{{\"zone\":{},\"effect\":{},\"color\":\"#{r:02x}{g:02x}{b:02x}\",\"period\":{},\"brightness\":{}}}",
                                json_str(LED_ZONES[i]), json_str(l.effect_name()), l.period(), l.brightness()
                            )
                        })
                        .collect::<Vec<_>>(),
                    )
                }
                None => (None, None, vec![]),
            },
            Err(_) => (None, None, vec![]),
        };
        let rates_s: Vec<String> = rates.iter().map(|r| r.to_string()).collect();
        println!(
            "{{\"name\":{},\"connection\":{},\"wired\":{},\"dpi\":{},\"dpi_min\":{},\"dpi_max\":{},\"dpi_step\":{},\"levels\":[{}],\"active_level\":{},\"default_level\":{},\"shift_level\":{},\"profile\":{},\"leds\":[{}],\"buttons\":[{}],\"actions\":[{}],\"rate\":{},\"rates\":[{}],\"battery\":{},\"battery_text\":{}}}",
            json_str(&m.name),
            json_str(&m.connection_text()),
            !m.via_receiver,
            opt(dpi),
            opt(range.as_ref().map(|r| r.low)),
            opt(range.as_ref().map(|r| r.high)),
            opt(range.as_ref().map(|r| r.step)),
            levels.join(","),
            opt(onboard.as_ref().map(|o| o.slot + 1)),
            opt(default_slot),
            opt(shift_slot),
            opt(onboard.as_ref().map(|o| o.profile)),
            leds.join(","),
            buttons_json.join(","),
            PRESETS.iter().map(|(id, text, _)| format!("{{\"id\":{},\"text\":{}}}", json_str(id), json_str(text))).collect::<Vec<_>>().join(","),
            opt(rate),
            rates_s.join(","),
            opt(battery.as_ref().and_then(|b| b.percent)),
            json_str(&battery.as_ref().map(|b| b.text()).unwrap_or_default()),
        );
        return Ok(());
    }
    println!("{}", m.name);
    let row = |k: &str, v: String| println!("  {k:<18} {v}");
    row("Conexão", m.connection_text());
    if let Some(d) = dpi {
        row("DPI", d.to_string());
    }
    if let Some(r) = &range {
        let what = if r.values.is_empty() { format!("{} a {} (passo {})", r.low, r.high, r.step) } else { format!("{:?}", r.values) };
        row("Faixa de DPI", what);
    }
    if let Some(o) = &onboard {
        let levels: Vec<String> = o
            .levels
            .iter()
            .enumerate()
            .filter(|(_, l)| **l != 0)
            .map(|(i, l)| if i == o.slot { format!("[{l}]") } else { l.to_string() })
            .collect();
        row("Níveis de DPI", format!("{}  (perfil {})", levels.join(" · "), o.profile));
    }
    if let Some(r) = rate {
        row("Taxa de relatório", format!("{r} Hz"));
    }
    if let Some(b) = &battery {
        row("Bateria", b.text());
    }
    Ok(())
}

fn dpi(m: &Mouse, args: &[String]) -> Result<()> {
    let Some(v) = args.iter().find(|a| !a.starts_with("--")) else {
        println!("{}", m.dpi()?);
        return Ok(());
    };
    let wanted: u32 = v.parse().map_err(|_| Error::msg(format!("DPI deve ser um número, recebeu {v:?}")))?;
    let applied = m.set_dpi(wanted)?;
    println!(
        "DPI definido em {applied}{}",
        if u32::from(applied) != wanted { format!(" (ajustado de {wanted} à faixa do sensor)") } else { String::new() }
    );
    // Com o monitor rodando, ele mesmo avisa ao notar a troca; evita aviso duplicado.
    if !args.iter().any(|a| a == "--no-toast") && !crate::watch::is_running(INSTANCE) {
        let mut n = Notifier::new();
        n.show("G703", &toast::dpi_text(applied));
        n.finish();
    }
    Ok(())
}

/// Perfil ativo, carregado da memória do mouse.
fn active_profile(m: &Mouse) -> Result<crate::mouse::Profile> {
    let number = m.active_profile()?;
    m.load_profiles()?
        .into_iter()
        .find(|p| p.number == number)
        .ok_or_else(|| Error::msg(format!("perfil {number} não encontrado na memória do mouse")))
}

/// Bytes que mudam entre dois setores, como "0x0003-0x0004, 0x00d0".
fn diff_text(before: &[u8], after: &[u8]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < before.len().min(after.len()) {
        if before[i] != after[i] {
            let start = i;
            while i + 1 < before.len().min(after.len()) && before[i + 1] != after[i + 1] {
                i += 1;
            }
            out.push(if start == i { format!("0x{start:04x}") } else { format!("0x{start:04x}-0x{i:04x}") });
        }
        i += 1;
    }
    out.join(", ")
}

/// Grava o perfil na memória do mouse (só pelo cabo) e manda o mouse recarregá-lo.
fn commit(m: &Mouse, p: crate::mouse::Profile, args: &[String]) -> Result<()> {
    let number = p.number;
    let mut all = m.load_profiles()?;
    let Some(slot) = all.iter_mut().find(|x| x.number == number) else {
        return Err(Error::msg("perfil sumiu da memória do mouse"));
    };
    let original = slot.data.clone();
    slot.data = p.data;
    if args.iter().any(|a| a == "--dry-run") {
        println!("simulação, nada foi gravado. Bytes do perfil {number} que mudariam: {}", diff_text(&original, &slot.data));
        return Ok(());
    }
    m.save_profiles(&mut all)?;
    // Só recarrega se o mouse já roda a própria memória; não troco o modo dele.
    if m.is_onboard_mode().unwrap_or(false) {
        m.set_active_profile(number)?;
    } else {
        println!("aviso: o mouse está em modo host (outro programa o controla); o perfil gravado vale quando ele voltar ao modo memória");
    }
    Ok(())
}

fn levels(m: &Mouse, args: &[String]) -> Result<()> {
    let mut p = active_profile(m)?;
    let flags = |name: &str| -> Result<Option<usize>> {
        let pos = args.iter().position(|a| a == &format!("--{name}"));
        match pos.and_then(|i| args.get(i + 1)) {
            None => Ok(None),
            Some(v) => v.parse::<usize>().map(Some).map_err(|_| Error::msg(format!("--{name} deve ser um número de 1 a {DPI_SLOTS}"))),
        }
    };
    let list = args.iter().find(|a| !a.starts_with("--") && a.contains(|c: char| c.is_ascii_digit()) && a.contains(','));
    let (default, shift) = (flags("default")?, flags("shift")?);
    if list.is_none() && default.is_none() && shift.is_none() {
        let lv = p.levels();
        for (i, l) in lv.iter().enumerate() {
            let tag = [(i == p.default_slot(), "padrão"), (i == p.shift_slot(), "shift")]
                .iter()
                .filter(|t| t.0)
                .map(|t| t.1)
                .collect::<Vec<_>>()
                .join(", ");
            println!("  nível {}  {:>6}  {}", i + 1, if *l == 0 { "—".into() } else { l.to_string() }, tag);
        }
        return Ok(());
    }
    let range = m.dpi_range().unwrap_or_default();
    if let Some(list) = list {
        let values: Vec<u32> = list
            .split(',')
            .map(|v| v.trim().parse::<u32>().map_err(|_| Error::msg(format!("DPI inválido: {v:?}"))))
            .collect::<Result<_>>()?;
        if values.len() != DPI_SLOTS {
            return Err(Error::msg(format!("informe {DPI_SLOTS} valores separados por vírgula (0 desliga um nível)")));
        }
        for (i, v) in values.iter().enumerate() {
            p.set_dpi(i, if *v == 0 { 0 } else { range.clamp(*v) });
        }
    }
    let slot = |n: usize| -> Result<usize> {
        if (1..=DPI_SLOTS).contains(&n) { Ok(n - 1) } else { Err(Error::msg(format!("nível deve ficar entre 1 e {DPI_SLOTS}"))) }
    };
    if let Some(n) = default {
        p.set_default_slot(slot(n)?);
    }
    if let Some(n) = shift {
        p.set_shift_slot(slot(n)?);
    }
    let lv = p.levels();
    if lv.iter().all(|l| *l == 0) {
        return Err(Error::msg("pelo menos um nível precisa ficar ligado"));
    }
    if lv[p.default_slot()] == 0 || lv[p.shift_slot()] == 0 {
        return Err(Error::msg("os níveis padrão e shift precisam estar ligados"));
    }
    commit(m, p, args)?;
    println!("níveis de DPI gravados no mouse");
    Ok(())
}

fn button_json(i: usize, a: &Action, s: &Action) -> String {
    let one = |x: &Action| {
        format!("{{\"id\":{},\"text\":{}}}", x.id().map_or("null".to_string(), |v| json_str(&v)), json_str(&x.describe()))
    };
    format!("{{\"index\":{},\"name\":{},\"action\":{},\"shift\":{}}}", i + 1, json_str(&button_name(i)), one(a), one(s))
}

fn button_count(m: &Mouse) -> usize {
    m.description().map(|d| d.buttons).unwrap_or(0).clamp(1, BUTTON_SLOTS)
}

fn buttons(m: &Mouse) -> Result<()> {
    let p = active_profile(m)?;
    for i in 0..button_count(m) {
        let (a, s) = (p.button(i, false), p.button(i, true));
        println!("  {}  {:<22} {:<26} G-Shift: {}", i + 1, button_name(i), a.describe(), s.describe());
    }
    println!("\nações: {}, key:<atalho> (ex.: key:ctrl+shift+a)", PRESETS.iter().map(|p| p.0).collect::<Vec<_>>().join(", "));
    Ok(())
}

fn button(m: &Mouse, args: &[String]) -> Result<()> {
    let count = button_count(m);
    let shift_flag = args.iter().any(|a| a == "--shift" || a == "--gshift");
    let pos: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    // (botão 0-based, G-Shift?, ação). Formas: `<n> <ação> [--shift]` ou vários `n=ação` / `n:shift=ação`.
    let mut edits: Vec<(usize, bool, Action)> = Vec::new();
    let parse_n = |t: &str| -> Result<usize> {
        let n: usize = t.parse().map_err(|_| Error::msg("o botão deve ser um número"))?;
        if n == 0 || n > count {
            return Err(Error::msg(format!("este mouse tem {count} botões (1 a {count})")));
        }
        Ok(n - 1)
    };
    if pos.iter().any(|a| a.contains('=')) {
        for a in &pos {
            let (left, act) = a.split_once('=').ok_or_else(|| Error::msg(format!("esperava n=ação, recebi {a:?}")))?;
            let (n, shifted) = match left.split_once(':') {
                Some((n, "shift")) => (n, true),
                Some(_) => return Err(Error::msg("depois de ':' só vale 'shift'")),
                None => (left, shift_flag),
            };
            edits.push((parse_n(n)?, shifted, Action::parse(act).map_err(Error::msg)?));
        }
    } else {
        let (Some(n), Some(act)) = (pos.first(), pos.get(1)) else {
            return Err(Error::msg("uso: logihub mouse button <n> <ação> [--shift]  (veja logihub mouse buttons)"));
        };
        edits.push((parse_n(n)?, shift_flag, Action::parse(act).map_err(Error::msg)?));
    }
    let mut p = active_profile(m)?;
    let had_click = p.has_primary_click(count);
    for (i, shifted, action) in &edits {
        p.set_button(*i, *action, *shifted);
    }
    if had_click && !p.has_primary_click(count) {
        return Err(Error::msg("o mouse precisa manter pelo menos um botão com clique esquerdo"));
    }
    commit(m, p, args)?;
    for (i, shifted, action) in &edits {
        println!("botão {} agora faz: {}{}", i + 1, action.describe(), if *shifted { " (G-Shift)" } else { "" });
    }
    Ok(())
}

fn led(m: &Mouse, args: &[String]) -> Result<()> {
    let mut p = active_profile(m)?;
    let mut pos: Vec<&String> = Vec::new();
    let mut flags: std::collections::HashMap<&str, &String> = std::collections::HashMap::new();
    let mut i = 0;
    while i < args.len() {
        if let Some(k) = args[i].strip_prefix("--") {
            if let Some(v) = args.get(i + 1) {
                flags.insert(k, v);
                i += 2;
                continue;
            }
        } else {
            pos.push(&args[i]);
        }
        i += 1;
    }
    let Some(effect) = pos.first() else {
        for (i, zone) in LED_ZONES.iter().enumerate() {
            let l = p.led(i);
            let (r, g, b) = l.color();
            println!("{zone:<10} {:<10} #{r:02x}{g:02x}{b:02x}  {} ms  {}%", l.effect_name(), l.period(), l.brightness());
        }
        return Ok(());
    };
    let zones: Vec<usize> = match flags.get("zone").map(|z| z.to_lowercase()).as_deref() {
        None | Some("todas") | Some("all") => (0..LED_SLOTS).collect(),
        Some("principal") | Some("main") | Some("dpi") => vec![0],
        Some("logo") => vec![1],
        Some(z) => return Err(Error::msg(format!("zona desconhecida {z:?} (principal, logo, todas)"))),
    };
    let num = |name: &str, default: u32| -> Result<u32> {
        flags.get(name).map_or(Ok(default), |v| v.parse().map_err(|_| Error::msg(format!("--{name} deve ser um número"))))
    };
    let color = match pos.get(1) {
        Some(c) => {
            let c = parse_color(c)?;
            (c.r, c.g, c.b)
        }
        None => (0x00, 0xB6, 0xFF),
    };
    let (period, bright) = (num("period", 4000)?, num("brightness", 100)?);
    let new = match effect.to_lowercase().as_str() {
        "off" | "desligar" | "apagar" => Led::off(),
        "static" | "fixa" | "fixo" | "cor" | "on" => Led::build(LED_FIXED, color, period, bright),
        "breathe" | "respirar" => Led::build(LED_BREATHING, color, period, bright),
        "cycle" | "ciclo" | "rainbow" => Led::build(LED_CYCLE, color, period.max(10000).min(20000), bright),
        other => return Err(Error::msg(format!("efeito desconhecido {other:?} (off, static, breathe, cycle)"))),
    };
    for z in &zones {
        p.set_led(*z, new);
    }
    commit(m, p, args)?;
    println!("LED gravado no mouse ({})", new.effect_name());
    Ok(())
}

fn rate(m: &Mouse, args: &[String]) -> Result<()> {
    let Some(v) = args.first() else {
        println!("{} Hz   (aceitas: {:?})", m.report_rate()?, m.report_rates()?);
        return Ok(());
    };
    let hz: u32 = v.trim_end_matches("Hz").trim_end_matches("hz").parse().map_err(|_| Error::msg(format!("taxa inválida {v:?}")))?;
    m.set_report_rate(hz)?;
    println!("taxa de relatório definida em {hz} Hz");
    Ok(())
}

fn info(m: &Mouse) -> Result<()> {
    println!("{}  (046d:{:04x}, {})", m.name, m.pid, m.connection_text());
    if let Ok(d) = m.description() {
        println!(
            "Memória de perfis: formato {} ({}), {} perfis ({} de fábrica), {} botões, setor de {} bytes",
            d.format,
            if d.format == crate::mouse::KNOWN_FORMAT { "conhecido, gravação liberada pelo cabo" } else { "DESCONHECIDO, gravação bloqueada" },
            d.profiles, d.rom_profiles, d.buttons, d.sector_size
        );
    }
    println!("\nFeatures HID++");
    let (features, err) = m.features();
    for f in &features {
        println!("  #{:<2} 0x{:04x} v{:<2} {}", f.index, f.id, f.version, feature_name(f.id));
    }
    err.map_or(Ok(()), Err)
}

fn raw(m: &Mouse, args: &[String]) -> Result<()> {
    let parse = |s: &str| u32::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|_| Error::msg(format!("hexadecimal inválido: {s:?}")));
    if args.len() < 2 {
        return Err(Error::msg("uso: logihub mouse raw <feature> <fn> [bytes...]  (hexadecimal)"));
    }
    let id = parse(&args[0])? as u16;
    let func = parse(&args[1])? as u8;
    let bytes: Result<Vec<u8>> = args[2..].iter().map(|b| parse(b).map(|v| v as u8)).collect();
    let r = m.call(id, func, &bytes?)?;
    println!("{}", r.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "));
    Ok(())
}

// --- monitor ------------------------------------------------------------------------

/// Decide quando um DPI merece aviso.
pub struct Announcer {
    last: Option<(u16, Instant)>,
    last_poll: Option<u16>,
}

impl Announcer {
    pub fn new() -> Self {
        Announcer { last: None, last_poll: None }
    }

    pub fn reset(&mut self) {
        self.last = None;
        self.last_poll = None;
    }

    fn fresh(&mut self, dpi: u16, now: Instant) -> bool {
        if matches!(self.last, Some((d, t)) if d == dpi && now.duration_since(t) < DEDUPE) {
            return false;
        }
        self.last = Some((dpi, now));
        true
    }

    /// Evento do botão de DPI: sempre é uma ação do usuário.
    pub fn from_event(&mut self, dpi: u16, now: Instant) -> bool {
        self.fresh(dpi, now)
    }

    /// Leitura periódica: só avisa se mudou desde a leitura anterior (a primeira só memoriza).
    pub fn from_poll(&mut self, dpi: u16, now: Instant) -> bool {
        let changed = matches!(self.last_poll, Some(prev) if prev != dpi);
        self.last_poll = Some(dpi);
        changed && self.fresh(dpi, now)
    }
}

fn watch_command(args: &[String]) -> i32 {
    match args.first().map(|a| a.to_lowercase()).as_deref() {
        Some("stop") | Some("parar") => finish(cmd_stop()),
        Some("autostart") | Some("inicializacao") | Some("inicialização") => {
            println!("{}", autostart_text());
            0
        }
        _ => watch(args.iter().any(|a| a == "--background")),
    }
}

pub fn watch(background: bool) -> i32 {
    if !crate::watch::single_instance(INSTANCE) {
        if !background {
            eprintln!("logihub: já existe um monitor de mouse rodando");
        }
        return 1;
    }
    let pid_file = pid_path();
    if let Some(dir) = pid_file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&pid_file, crate::voice::pid_file_text(std::process::id(), None));
    if background {
        crate::watch::hide_console();
    } else {
        println!("avisando trocas de DPI do G703 (Ctrl+C para sair)");
    }

    let mut notifier = Notifier::new();
    let mut announcer = Announcer::new();
    let mut mouse: Option<Mouse> = None;
    let mut last_tick = SystemTime::now();
    let mut last_poll = Instant::now();
    loop {
        let now = SystemTime::now();
        if now.duration_since(last_tick).map_or(false, |d| d > SLEEP_GAP) {
            mouse = None; // o PC acabou de acordar: reabre
            announcer.reset();
        }
        last_tick = now;

        if mouse.is_none() {
            match Mouse::open() {
                Ok(m) => {
                    if !background {
                        println!("conectado: {} ({})", m.name, m.connection_text());
                    }
                    if let Ok(d) = m.dpi() {
                        announcer.from_poll(d, Instant::now()); // só memoriza
                    }
                    mouse = Some(m);
                }
                Err(_) => {
                    sleep(POLL);
                    continue;
                }
            }
        }
        if crate::mouse::write_in_progress() {
            sleep(Duration::from_millis(300)); // outro processo grava na memória do mouse: não interferir
            continue;
        }
        let m = mouse.as_ref().unwrap();
        let name = short_name(&m.name);
        let mut lost = false;
        match m.dev.next_event(Duration::from_millis(500)) {
            Ok(Some(ev)) => {
                if let Some(dpi) = m.dpi_from_event(&ev) {
                    if announcer.from_event(dpi, Instant::now()) {
                        say(&mut notifier, &name, dpi, background);
                    }
                }
            }
            Ok(None) => {}
            Err(Error::Hid(_)) | Err(Error::NotFound) => lost = true,
            Err(_) => {}
        }
        if !lost && last_poll.elapsed() >= POLL {
            last_poll = Instant::now();
            match m.dpi() {
                Ok(d) => {
                    if announcer.from_poll(d, Instant::now()) {
                        say(&mut notifier, &name, d, background);
                    }
                }
                Err(Error::Hid(_)) | Err(Error::NotFound) => lost = true,
                Err(_) => {} // mouse dormindo: tenta de novo depois
            }
        }
        if lost {
            mouse = None;
            announcer.reset();
            sleep(POLL);
        }
    }
}

fn short_name(name: &str) -> String {
    if name.to_uppercase().contains("G703") { "G703".into() } else { name.to_string() }
}

fn say(n: &mut Notifier, name: &str, dpi: u16, background: bool) {
    if !background {
        println!("DPI: {dpi}");
    }
    n.show(name, &toast::dpi_text(dpi));
}

// --- início com o Windows ------------------------------------------------------------

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const RUN_VALUE: &str = "logihub-mouse-watch";

#[cfg(windows)]
pub fn install(no_start: bool) -> Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    if crate::hub::is_installed() {
        return Err(Error::msg(crate::hub::INSTALLED_MESSAGE));
    }
    // Roda como logihub-dpi.exe (cópia do logihub.exe), para se distinguir no Gerenciador de Tarefas.
    let exe = crate::roles::launcher(crate::roles::Role::Mouse);
    let line = format!("\"{}\" mouse watch --background", exe.display());
    let ok = Command::new("reg")
        .args(["add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &line, "/f"])
        .status()
        .map_err(|e| Error::msg(format!("reg add: {e}")))?
        .success();
    if !ok {
        return Err(Error::msg("não foi possível gravar no registro"));
    }
    if !no_start && !crate::watch::is_running(INSTANCE) {
        Command::new(&exe)
            .args(["mouse", "watch", "--background"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0000_0008)
            .spawn()
            .map_err(|e| Error::msg(format!("iniciar: {e}")))?;
    }
    println!("instalado: o aviso de DPI inicia com o Windows (não mova o logihub.exe)");
    Ok(())
}

#[cfg(windows)]
pub fn uninstall() -> Result<()> {
    let ok = std::process::Command::new("reg")
        .args(["delete", RUN_KEY, "/v", RUN_VALUE, "/f"])
        .status()
        .map_err(|e| Error::msg(format!("reg delete: {e}")))?
        .success();
    if !ok {
        return Err(Error::msg("nada para remover"));
    }
    println!("removido da inicialização; \"logihub mouse watch stop\" encerra o que estiver rodando");
    Ok(())
}

#[cfg(windows)]
fn autostart_text() -> String {
    let out = std::process::Command::new("reg").args(["query", RUN_KEY, "/v", RUN_VALUE]).output();
    let registered = out
        .map(|o| o.status.success() && crate::voice::parse_run_entry(&String::from_utf8_lossy(&o.stdout), RUN_VALUE).is_some())
        .unwrap_or(false);
    format!(
        "inicialização: {}\nem execução: {}",
        if registered { "ligada" } else { "desligada" },
        if crate::watch::is_running(INSTANCE) { "sim" } else { "não" }
    )
}

#[cfg(windows)]
fn cmd_stop() -> Result<()> {
    match crate::voice::stop_instance(INSTANCE, &pid_path(), "mouse watch") {
        Ok(true) => println!("monitor de mouse encerrado"),
        Ok(false) => println!("não há monitor de mouse em execução"),
        Err(e) => return Err(Error::msg(e)),
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn install(_: bool) -> Result<()> {
    Err(Error::msg("\"mouse install\" só existe no Windows"))
}
#[cfg(not(windows))]
pub fn uninstall() -> Result<()> {
    Err(Error::msg("\"mouse uninstall\" só existe no Windows"))
}
#[cfg(not(windows))]
fn autostart_text() -> String {
    "só existe no Windows".into()
}
#[cfg(not(windows))]
fn cmd_stop() -> Result<()> {
    Err(Error::msg("\"mouse watch stop\" só existe no Windows"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_poll_only_remembers() {
        let mut a = Announcer::new();
        let t = Instant::now();
        assert!(!a.from_poll(800, t));
        assert!(!a.from_poll(800, t));
        assert!(a.from_poll(1600, t));
    }

    #[test]
    fn event_then_poll_same_value_is_one_notice() {
        let mut a = Announcer::new();
        let t = Instant::now();
        a.from_poll(800, t);
        assert!(a.from_event(1600, t));
        assert!(!a.from_poll(1600, t)); // a leitura periódica confirma o mesmo valor
    }

    #[test]
    fn stale_poll_never_repeats_after_event() {
        let mut a = Announcer::new();
        let t = Instant::now();
        a.from_poll(800, t);
        assert!(a.from_event(3200, t));
        // sensor "preso" em 800 na leitura: não houve mudança entre leituras, nada a avisar
        assert!(!a.from_poll(800, t));
    }

    #[test]
    fn json_escapes() {
        assert_eq!(json_str("a\"b\\c"), "\"a\\\"b\\\\c\"");
    }
}
