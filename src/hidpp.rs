//! Cliente HID++ 2.0 mínimo da Logitech.
//!
//! Port em Rust do pacote `internal/hidpp` do g733-control (Go). Como aqui só
//! existe CLI, a leitura é síncrona: cada `request` escreve um relatório longo
//! e lê relatórios até achar a resposta com o mesmo feature/função/swId,
//! ignorando notificações do fone e relatórios de outros dispositivos.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::time::{Duration, Instant};

pub const REPORT_SHORT: u8 = 0x10;
pub const REPORT_LONG: u8 = 0x11;
pub const LONG_LEN: usize = 20;
/// Número de bytes de parâmetro num relatório HID++ longo.
pub const PAYLOAD_LEN: usize = LONG_LEN - 4;
const ERR_SHORT_SUB: u8 = 0x8F; // erro HID++ 1.0
const ERR_LONG_SUB: u8 = 0xFF; // erro HID++ 2.0

/// Quanto tempo uma requisição espera pela resposta.
/// Timeout padrão ampliado para acomodar respostas mais lentas do dongle/headset.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(2500);
const MIN_TIMEOUT_MS: u64 = 800;
const MAX_TIMEOUT_MS: u64 = 10000;

fn trace_enabled() -> bool {
    std::env::var("LOGIHUB_HID_TRACE")
        .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

fn hex_bytes(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
}

/// Timeout configurável para diagnóstico; valores fora da faixa são ignorados.
fn configured_timeout() -> Duration {
    let ms = std::env::var("LOGIHUB_HID_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| (MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(v))
        .unwrap_or(DEFAULT_TIMEOUT.as_millis() as u64);
    Duration::from_millis(ms)
}
const READ_POLL_MS: u128 = 100;

pub type Payload = [u8; PAYLOAD_LEN];

#[derive(Debug)]
pub enum Error {
    /// Dongle não encontrado.
    NotFound,
    /// O fone não respondeu a tempo.
    Timeout,
    /// Falha de I/O no HID (dongle removido, etc.).
    Hid(String),
    /// O fone devolveu um relatório de erro HID++.
    Device { feature_index: u8, function: u8, code: u8 },
    /// Feature não suportada por este fone.
    Unsupported(String),
    /// Erro de uso / validação.
    Msg(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn msg(s: impl Into<String>) -> Self {
        Error::Msg(s.into())
    }
}

fn error_name(code: u8) -> &'static str {
    match code {
        0x01 => "Unknown",
        0x02 => "InvalidArgument",
        0x03 => "OutOfRange",
        0x04 => "HWError",
        0x05 => "LogitechInternal",
        0x06 => "InvalidFeatureIndex",
        0x07 => "InvalidFunctionID",
        0x08 => "Busy",
        0x09 => "Unsupported",
        _ => "?",
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound => write!(f, "dispositivo não encontrado"),
            Error::Timeout => write!(f, "o fone não respondeu"),
            Error::Hid(e) => write!(f, "erro de HID: {e}"),
            Error::Device { feature_index, function, code } => write!(
                f,
                "erro HID++ 0x{code:02x} ({}) na feature #{feature_index} fn {function}",
                error_name(*code)
            ),
            Error::Unsupported(s) => write!(f, "feature não suportada: {s}"),
            Error::Msg(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for Error {}

/// Conexão HID crua. `read_timeout` devolve `Ok(0)` se nada chegou no prazo.
pub trait Transport {
    fn write(&self, data: &[u8]) -> Result<usize>;
    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize>;
}

/// Uma entrada da tabela de features do dispositivo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Feature {
    pub id: u16,
    pub index: u8,
    pub version: u8,
}

pub struct Device {
    t: Box<dyn Transport>,
    device_index: u8,
    timeout: Duration,
    /// Marca as nossas requisições (1-15; 0 = evento do dispositivo). Aleatório
    /// por processo para dois `logihub` no mesmo dongle não trocarem respostas.
    sw_id: u8,
    features: RefCell<HashMap<u16, Feature>>,
    /// Notificações (swId 0) que chegaram enquanto esperávamos uma resposta;
    /// `next_event` as entrega depois, para nenhum evento do mouse se perder.
    backlog: RefCell<VecDeque<Vec<u8>>>,
}

/// Máximo de notificações guardadas até alguém chamar `next_event`.
const BACKLOG_MAX: usize = 64;

/// Notificação espontânea do dispositivo (por exemplo, o mouse trocou de DPI).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub feature_index: u8,
    pub event: u8,
    pub params: Payload,
}

fn random_sw_id() -> u8 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let mixed = nanos ^ std::process::id().rotate_left(13);
    (mixed % 15) as u8 + 1
}

fn pad(b: &[u8]) -> Payload {
    let mut out = [0u8; PAYLOAD_LEN];
    let n = b.len().min(PAYLOAD_LEN);
    out[..n].copy_from_slice(&b[..n]);
    out
}

impl Device {
    pub fn new(t: Box<dyn Transport>, device_index: u8, timeout: Duration) -> Self {
        Self::with_sw_id(t, device_index, timeout, random_sw_id())
    }

    pub fn with_sw_id(t: Box<dyn Transport>, device_index: u8, timeout: Duration, sw_id: u8) -> Self {
        Device {
            t,
            device_index,
            timeout: if timeout.is_zero() { DEFAULT_TIMEOUT } else { timeout },
            sw_id: sw_id.clamp(1, 15),
            features: RefCell::new(HashMap::new()),
            backlog: RefCell::new(VecDeque::new()),
        }
    }

    /// Troca o endereço do dispositivo (slot 1-6 de um receptor) sem reabrir o HID.
    pub fn select_index(&mut self, device_index: u8) {
        self.device_index = device_index;
        self.features.borrow_mut().clear();
        self.backlog.borrow_mut().clear();
    }

    pub fn device_index(&self) -> u8 {
        self.device_index
    }

    /// Ajusta o tempo de espera das requisições (mínimo 1 ms).
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout.max(Duration::from_millis(1));
    }

    /// Relatório HID++ de notificação deste dispositivo (não é erro nem resposta).
    fn is_notification(&self, p: &[u8]) -> bool {
        p.len() >= 4
            && (p[0] == REPORT_SHORT || p[0] == REPORT_LONG)
            && p[1] == self.device_index
            && p[2] != ERR_LONG_SUB
            && p[2] != ERR_SHORT_SUB
            && p[3] & 0x0F == 0
    }

    fn keep_notification(&self, p: &[u8]) {
        if self.is_notification(p) {
            let mut q = self.backlog.borrow_mut();
            if q.len() >= BACKLOG_MAX {
                q.pop_front();
            }
            q.push_back(p.to_vec());
        }
    }

    /// Próxima notificação do dispositivo, ou `None` se nada chegou em `timeout`.
    /// Os relatórios guardados durante `request` saem primeiro.
    pub fn next_event(&self, timeout: Duration) -> Result<Option<Event>> {
        let deadline = Instant::now() + timeout;
        let mut buf = [0u8; 64];
        loop {
            let queued = self.backlog.borrow_mut().pop_front();
            let report = match queued {
                Some(r) => r,
                None => {
                    let now = Instant::now();
                    if now >= deadline {
                        return Ok(None);
                    }
                    let wait = (deadline - now).as_millis().clamp(1, READ_POLL_MS) as i32;
                    let n = self.t.read_timeout(&mut buf, wait)?;
                    if n == 0 {
                        continue;
                    }
                    buf[..n].to_vec()
                }
            };
            if trace_enabled() {
                eprintln!("HID RX [evento?]: {}", hex_bytes(&report));
            }
            if !self.is_notification(&report) {
                continue;
            }
            return Ok(Some(Event { feature_index: report[2], event: report[3] >> 4, params: pad(&report[4..]) }));
        }
    }

    /// Faz uma chamada HID++ 2.0 e devolve o payload da resposta, sempre com
    /// `PAYLOAD_LEN` bytes (preenchido com zeros) para poder indexar sem medo.
    pub fn request(&self, feature_index: u8, function: u8, params: &[u8]) -> Result<Payload> {
        if params.len() > PAYLOAD_LEN {
            return Err(Error::msg(format!(
                "parâmetros demais ({} > {PAYLOAD_LEN})",
                params.len()
            )));
        }

        // Descarta respostas atrasadas de requisições anteriores.
        let mut buf = [0u8; 64];
        for _ in 0..32 {
            let n = self.t.read_timeout(&mut buf, 0)?;
            if n == 0 {
                break;
            }
            if trace_enabled() {
                eprintln!("HID RX [fila antiga]: {}", hex_bytes(&buf[..n]));
            }
            self.keep_notification(&buf[..n]);
        }

        let fn_sw = ((function & 0x0F) << 4) | self.sw_id;
        let mut msg = [0u8; LONG_LEN];
        msg[0] = REPORT_LONG;
        msg[1] = self.device_index;
        msg[2] = feature_index;
        msg[3] = fn_sw;
        msg[4..4 + params.len()].copy_from_slice(params);
        if trace_enabled() {
            eprintln!(
                "HID TX [feature_index=0x{feature_index:02x}, fn={function:x}, sw_id={} timeout={}ms]: {}",
                self.sw_id,
                self.timeout.as_millis(),
                hex_bytes(&msg)
            );
        }
        let written = self.t.write(&msg)?;
        if written != msg.len() {
            return Err(Error::Hid(format!(
                "escrita HID incompleta: {written} de {} bytes",
                msg.len()
            )));
        }

        let started = Instant::now();
        let deadline = started + self.timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                if trace_enabled() {
                    eprintln!("HID timeout: nenhuma resposta correspondente após {}ms", started.elapsed().as_millis());
                }
                return Err(Error::Timeout);
            }
            let wait = (deadline - now).as_millis().clamp(1, READ_POLL_MS) as i32;
            let n = self.t.read_timeout(&mut buf, wait)?;
            if n == 0 {
                continue;
            }
            if trace_enabled() {
                eprintln!("HID RX [{} bytes, +{}ms]: {}", n, started.elapsed().as_millis(), hex_bytes(&buf[..n]));
            }
            if n < 4 {
                if trace_enabled() {
                    eprintln!("HID RX ignorado: relatório curto demais para HID++");
                }
                continue;
            }
            let p = &buf[..n];
            if (p[0] != REPORT_SHORT && p[0] != REPORT_LONG) || p[1] != self.device_index {
                if trace_enabled() {
                    eprintln!("HID RX ignorado: tipo de relatório ou índice de dispositivo diferente");
                }
                continue; // não é HID++ (teclas de mídia etc.) ou outro índice
            }
            let is_err = p[2] == ERR_LONG_SUB || p[2] == ERR_SHORT_SUB;
            if is_err && n >= 6 && p[3] == feature_index && p[4] == fn_sw {
                if trace_enabled() {
                    eprintln!("HID++ erro correspondente: código 0x{:02x}", p[5]);
                }
                return Err(Error::Device { feature_index, function, code: p[5] });
            }
            if is_err && trace_enabled() {
                eprintln!("HID RX é um relatório de erro, mas não corresponde à requisição atual");
            }
            if !is_err && p[2] == feature_index && p[3] == fn_sw {
                if trace_enabled() {
                    eprintln!("HID resposta correspondente após {}ms", started.elapsed().as_millis());
                }
                return Ok(pad(&p[4..]));
            }
            if trace_enabled() {
                eprintln!("HID RX ignorado: não corresponde à feature/função/swId aguardados");
            }
            // Notificação (guardada para `next_event`) ou resposta de outra pessoa.
            self.keep_notification(p);
        }
        // unreachable: loop termina pelo deadline acima
    }

    /// Confere se o fone (não só o dongle) responde (root getProtocolVersion).
    pub fn ping(&self) -> Result<()> {
        const TOKEN: u8 = 0x5A;
        let r = self.request(0x00, 1, &[0, 0, TOKEN])?;
        if r[2] != TOKEN {
            return Err(Error::msg(format!("ping: token inesperado 0x{:02x}", r[2])));
        }
        Ok(())
    }

    /// Resolve o ID de uma feature para o índice na tabela (com cache).
    pub fn feature(&self, id: u16) -> Result<Feature> {
        if id == 0x0000 {
            return Ok(Feature { id: 0, index: 0, version: 0 });
        }
        if let Some(f) = self.features.borrow().get(&id) {
            return Ok(*f);
        }
        let r = self.request(0x00, 0, &[(id >> 8) as u8, id as u8])?;
        if r[0] == 0 {
            return Err(Error::Unsupported(format!("0x{id:04x}")));
        }
        let f = Feature { id, index: r[0], version: r[2] };
        self.features.borrow_mut().insert(id, f);
        Ok(f)
    }

    /// Percorre a tabela FeatureSet (0x0001). Em caso de erro no meio devolve
    /// o que já leu junto com o erro.
    pub fn list_features(&self) -> (Vec<Feature>, Option<Error>) {
        let mut out = vec![Feature { id: 0, index: 0, version: 0 }];
        let fs = match self.feature(0x0001) {
            Ok(f) => f,
            Err(e) => return (out, Some(e)),
        };
        let count = match self.request(fs.index, 0, &[]) {
            Ok(r) => r[0],
            Err(e) => return (out, Some(e)),
        };
        for i in 1..=count {
            let e = match self.request(fs.index, 1, &[i]) {
                Ok(e) => e,
                Err(err) => return (out, Some(err)),
            };
            let id = (u16::from(e[0]) << 8) | u16::from(e[1]);
            let version = self.feature(id).map(|f| f.version).unwrap_or(0);
            out.push(Feature { id, index: i, version });
        }
        (out, None)
    }
}

// --- transporte real (hidapi) ---------------------------------------------------

struct HidTransport {
    dev: hidapi::HidDevice,
}

impl Transport for HidTransport {
    fn write(&self, data: &[u8]) -> Result<usize> {
        self.dev.write(data).map_err(|e| Error::Hid(e.to_string()))
    }

    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        self.dev
            .read_timeout(buf, timeout_ms)
            .map_err(|e| Error::Hid(e.to_string()))
    }
}

/// Procura a interface HID de `vid:pid` que expõe `usage_page` (a página HID++,
/// 0xFF43 nos headsets Logitech) e abre um `Device` nela.
pub fn open(vid: u16, pid: u16, usage_page: u16, device_index: u8) -> Result<Device> {
    // Usage da coleção HID++ longa dos headsets Logitech; preferida quando o
    // Windows lista mais de uma coleção na mesma usage page.
    open_with(vid, pid, usage_page, 0x0202, device_index)
}

/// Como `open`, escolhendo a coleção HID de `preferred_usage` quando há mais de uma na
/// mesma usage page (mouses e receptores: página 0xFF00, usage 0x0002 = relatório longo).
pub fn open_with(vid: u16, pid: u16, usage_page: u16, preferred_usage: u16, device_index: u8) -> Result<Device> {
    let api = hidapi::HidApi::new().map_err(|e| Error::Hid(format!("init: {e}")))?;
    let mut chosen: Option<(bool, std::ffi::CString)> = None;
    for info in api.device_list() {
        if info.vendor_id() != vid || info.product_id() != pid || info.usage_page() != usage_page {
            continue;
        }
        let preferred = info.usage() == preferred_usage;
        let better = match &chosen {
            None => true,
            Some((was_preferred, _)) => preferred && !was_preferred,
        };
        if better {
            chosen = Some((preferred, info.path().to_owned()));
        }
    }
    let Some((_, path)) = chosen else {
        return Err(Error::NotFound);
    };
    let dev = api
        .open_path(&path)
        .map_err(|e| Error::Hid(format!("abrir {vid:04x}:{pid:04x}: {e}")))?;
    let timeout = configured_timeout();
    if trace_enabled() {
        eprintln!("HID diagnóstico ativo; timeout configurado: {}ms", timeout.as_millis());
    }
    Ok(Device::new(Box::new(HidTransport { dev }), device_index, timeout))
}

#[cfg(test)]
pub mod mock {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    /// Transporte falso: guarda o que foi escrito e responde com relatórios
    /// pré-montados (ou calculados a partir da requisição).
    pub struct Mock {
        pub written: std::rc::Rc<RefCell<Vec<Vec<u8>>>>,
        pub inbox: RefCell<VecDeque<Vec<u8>>>,
        #[allow(clippy::type_complexity)]
        pub responder: Box<dyn Fn(&[u8]) -> Vec<Vec<u8>>>,
    }

    impl Transport for Mock {
        fn write(&self, data: &[u8]) -> Result<usize> {
            self.written.borrow_mut().push(data.to_vec());
            let replies = (self.responder)(data);
            self.inbox.borrow_mut().extend(replies);
            Ok(data.len())
        }

        fn read_timeout(&self, buf: &mut [u8], _timeout_ms: i32) -> Result<usize> {
            match self.inbox.borrow_mut().pop_front() {
                Some(r) => {
                    buf[..r.len()].copy_from_slice(&r);
                    Ok(r.len())
                }
                None => Ok(0),
            }
        }
    }

    pub fn reply(req: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut r = vec![0u8; LONG_LEN];
        r[0] = REPORT_LONG;
        r[1] = req[1];
        r[2] = req[2];
        r[3] = req[3];
        r[4..4 + payload.len()].copy_from_slice(payload);
        r
    }

    pub fn device(
        sw_id: u8,
        responder: impl Fn(&[u8]) -> Vec<Vec<u8>> + 'static,
    ) -> (Device, std::rc::Rc<RefCell<Vec<Vec<u8>>>>) {
        let written = std::rc::Rc::new(RefCell::new(Vec::new()));
        let m = Mock {
            written: written.clone(),
            inbox: RefCell::new(VecDeque::new()),
            responder: Box::new(responder),
        };
        (
            Device::with_sw_id(Box::new(m), 0xFF, Duration::from_millis(50), sw_id),
            written,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::mock::*;
    use super::*;

    #[test]
    fn request_matches_reply_and_pads() {
        let (d, w) = device(3, |req| vec![reply(req, &[1, 2, 3])]);
        let r = d.request(5, 2, &[9]).unwrap();
        assert_eq!(&r[..4], &[1, 2, 3, 0]);
        let sent = &w.borrow()[0];
        assert_eq!(sent.len(), LONG_LEN);
        assert_eq!(&sent[..5], &[REPORT_LONG, 0xFF, 5, 0x23, 9]);
    }

    #[test]
    fn ignores_notifications_and_other_devices() {
        let (d, _) = device(4, |req| {
            let mut note = reply(req, &[0xAA]);
            note[3] = 0x00; // swId 0 = evento
            let mut other = reply(req, &[0xBB]);
            other[1] = 0x01; // outro índice de dispositivo
            vec![note, other, reply(req, &[7])]
        });
        assert_eq!(d.request(2, 0, &[]).unwrap()[0], 7);
    }

    #[test]
    fn device_error_is_reported() {
        let (d, _) = device(2, |req| {
            let mut e = vec![0u8; LONG_LEN];
            e[0] = REPORT_LONG;
            e[1] = req[1];
            e[2] = ERR_LONG_SUB;
            e[3] = req[2];
            e[4] = req[3];
            e[5] = 0x03;
            vec![e]
        });
        match d.request(2, 1, &[]) {
            Err(Error::Device { code: 0x03, feature_index: 2, function: 1 }) => {}
            other => panic!("inesperado: {other:?}"),
        }
    }

    #[test]
    fn times_out_without_reply() {
        let (d, _) = device(1, |_| vec![]);
        assert!(matches!(d.request(1, 0, &[]), Err(Error::Timeout)));
    }

    #[test]
    fn too_many_params_rejected() {
        let (d, _) = device(1, |_| vec![]);
        assert!(d.request(1, 0, &[0u8; PAYLOAD_LEN + 1]).is_err());
    }

    #[test]
    fn feature_lookup_is_cached_and_detects_missing() {
        let (d, w) = device(5, |req| {
            let id = (u16::from(req[4]) << 8) | u16::from(req[5]);
            match id {
                0x8070 => vec![reply(req, &[7, 0, 3])],
                _ => vec![reply(req, &[0, 0, 0])],
            }
        });
        let f = d.feature(0x8070).unwrap();
        assert_eq!((f.index, f.version), (7, 3));
        d.feature(0x8070).unwrap();
        assert_eq!(w.borrow().len(), 1, "segunda busca deve vir do cache");
        assert!(matches!(d.feature(0x1234), Err(Error::Unsupported(_))));
    }
}
