//! Windows: captura o microfone do G733, passa pelo Blue VO!CE e entrega o resultado a um
//! dispositivo de saída — normalmente um cabo virtual (VB-Cable). Os aplicativos (Discord,
//! jogos, OBS) usam a outra ponta do cabo ("CABLE Output") como microfone.
//!
//! É o equivalente, no Windows, do `bluevoice-bridge` do LGHub (que no Linux cria um
//! microfone virtual no PipeWire). O Windows não tem microfone virtual embutido, por isso o
//! cabo virtual é um driver à parte.
//!
//! ```text
//! microfone G733 ──► Engine (Blue VO!CE, blocos de 256) ──► fila ──► "CABLE Input"
//! ```
//!
//! Se o fone desliga ou o dispositivo some, a sessão termina e uma nova é tentada a cada
//! poucos segundos. O arquivo de parâmetros é relido sempre que muda.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, SystemTime};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};

use super::engine::{Dsp, Engine};
use super::micopt::{Micopt, Symbols, WinDll};
use super::params::Params;

pub struct Options {
    pub dll: PathBuf,
    pub params_file: PathBuf,
    /// Trecho do nome do microfone (sem diferenciar maiúsculas).
    pub input: String,
    /// Trecho do nome da saída virtual (VB-CABLE).
    pub output: String,
    /// Trecho opcional do nome da saída física para monitorar a voz processada.
    pub monitor: Option<String>,
}

/// Tempo entre tentativas quando o fone/cabo não está disponível.
const RETRY: Duration = Duration::from_secs(3);
/// Verificação do arquivo de parâmetros.
const POLL: Duration = Duration::from_millis(250);

/// Nomes dos dispositivos de entrada e de saída que o Windows está mostrando.
pub fn devices() -> Result<(Vec<String>, Vec<String>), String> {
    let host = cpal::default_host();
    let ins = host.input_devices().map_err(|e| e.to_string())?.filter_map(|d| d.name().ok()).collect();
    let outs = host.output_devices().map_err(|e| e.to_string())?.filter_map(|d| d.name().ok()).collect();
    Ok((ins, outs))
}

fn find(mut devs: impl Iterator<Item = cpal::Device>, needle: &str) -> Option<cpal::Device> {
    let n = needle.to_lowercase();
    devs.find(|d| d.name().is_ok_and(|x| x.to_lowercase().contains(&n)))
}

pub fn load_params(path: &std::path::Path) -> Params {
    std::fs::read_to_string(path).map(|t| Params::parse(&t)).unwrap_or_default()
}

fn modified(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn new_instance(lib: &Arc<WinDll>, rate: u32, params: &Params) -> Result<Micopt, String> {
    let lib: Arc<dyn Symbols> = lib.clone();
    let mut m = Micopt::new(lib, rate)?;
    m.apply(params);
    Ok(m)
}

/// Fila entre a captura e a saída. A saída só começa depois de juntar um pouco de áudio
/// (absorve a diferença de ritmo entre os dois dispositivos) e, se a fila crescer demais
/// (relógios diferentes), joga fora o excesso em vez de acumular atraso.
struct Ring {
    q: VecDeque<f32>,
    primed: bool,
    prime: usize,
    max: usize,
}

impl Ring {
    fn new(block: usize) -> Ring {
        Ring { q: VecDeque::with_capacity(block * 16), primed: false, prime: block * 2, max: block * 8 }
    }

    fn push(&mut self, s: &[f32]) {
        self.q.extend(s.iter().copied());
        if self.q.len() > self.max {
            let drop = self.q.len() - self.prime;
            self.q.drain(..drop);
        }
    }

    fn next(&mut self) -> f32 {
        if !self.primed {
            if self.q.len() < self.prime {
                return 0.0;
            }
            self.primed = true;
        }
        match self.q.pop_front() {
            Some(v) => v,
            None => {
                self.primed = false; // faltou áudio: silêncio e junta de novo
                0.0
            }
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn build_input<T>(
    dev: &cpal::Device,
    cfg: &StreamConfig,
    mut engine: Engine<Micopt>,
    pending: Arc<Mutex<Option<Micopt>>>,
    ring: Arc<Mutex<Ring>>,
    monitor_ring: Option<Arc<Mutex<Ring>>>,
    failed: Arc<AtomicBool>,
) -> Result<Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = cfg.channels as usize;
    let mut mono: Vec<f32> = Vec::with_capacity(8192);
    let mut done: Vec<f32> = Vec::with_capacity(8192);
    dev.build_input_stream(
        cfg,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            mono.clear();
            for frame in data.chunks(channels) {
                let mut acc = 0.0f32;
                for s in frame {
                    acc += f32::from_sample(*s);
                }
                mono.push(acc / frame.len() as f32);
            }
            if let Ok(mut slot) = pending.try_lock() {
                if let Some(m) = slot.take() {
                    engine.install(m);
                }
            }
            done.clear();
            engine.push(&mono, &mut done);
            if !done.is_empty() {
                lock(&ring).push(&done);
                if let Some(monitor) = &monitor_ring {
                    lock(monitor).push(&done);
                }
            }
        },
        move |e| {
            eprintln!("logihub voice: microfone: {e}");
            failed.store(true, Ordering::SeqCst);
        },
        None,
    )
    .map_err(|e| format!("abrir o microfone: {e}"))
}

fn build_output<T>(
    dev: &cpal::Device,
    cfg: &StreamConfig,
    ring: Arc<Mutex<Ring>>,
    failed: Arc<AtomicBool>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = cfg.channels as usize;
    dev.build_output_stream(
        cfg,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            let mut r = lock(&ring);
            for frame in data.chunks_mut(channels) {
                let v = T::from_sample(r.next());
                for o in frame.iter_mut() {
                    *o = v;
                }
            }
        },
        move |e| {
            eprintln!("logihub voice: saída: {e}");
            failed.store(true, Ordering::SeqCst);
        },
        None,
    )
    .map_err(|e| format!("abrir a saída: {e}"))
}

/// Uma sessão: do momento em que os dois dispositivos existem até um deles falhar.
fn session(opts: &Options, lib: &Arc<WinDll>, verbose: bool) -> Result<(), String> {
    let host = cpal::default_host();
    let in_dev = find(host.input_devices().map_err(|e| e.to_string())?, &opts.input)
        .ok_or_else(|| format!("microfone com {:?} no nome não encontrado (fone desligado? veja \"logihub voice devices\")", opts.input))?;
    let out_dev = find(host.output_devices().map_err(|e| e.to_string())?, &opts.output)
        .ok_or_else(|| format!("saída com {:?} no nome não encontrada (o cabo virtual está instalado? veja \"logihub voice devices\")", opts.output))?;

    let in_cfg = in_dev.default_input_config().map_err(|e| format!("formato do microfone: {e}"))?;
    let out_cfg = out_dev.default_output_config().map_err(|e| format!("formato da saída: {e}"))?;
    let rate = in_cfg.sample_rate().0;
    if out_cfg.sample_rate().0 != rate {
        return Err(format!(
            "o microfone roda a {rate} Hz e a saída a {} Hz; ajuste os dois para o mesmo valor (48000 Hz) em \
             Configurações > Som > Propriedades do dispositivo (ou no painel de som clássico, aba Avançado)",
            out_cfg.sample_rate().0
        ));
    }

    let monitor_dev = if let Some(name) = opts.monitor.as_deref() {
        let dev = find(host.output_devices().map_err(|e| e.to_string())?, name)
            .ok_or_else(|| format!("saída de monitoramento com {name:?} não encontrada"))?;
        let cfg = dev.default_output_config().map_err(|e| format!("formato da saída de monitoramento: {e}"))?;
        if cfg.sample_rate().0 != rate {
            return Err(format!("o microfone roda a {rate} Hz e o monitoramento a {} Hz; configure ambos para a mesma taxa (preferencialmente 48000 Hz)", cfg.sample_rate().0));
        }
        Some((dev, cfg))
    } else { None };

    let first = new_instance(lib, rate, &load_params(&opts.params_file))?;
    let ring = Arc::new(Mutex::new(Ring::new(first.block())));
    let monitor_ring = monitor_dev.as_ref().map(|_| Arc::new(Mutex::new(Ring::new(first.block()))));
    let pending: Arc<Mutex<Option<Micopt>>> = Arc::new(Mutex::new(None));
    let failed = Arc::new(AtomicBool::new(false));

    let in_conf: StreamConfig = in_cfg.config();
    let out_conf: StreamConfig = out_cfg.config();
    let engine = Engine::new(first);
    let in_stream = match in_cfg.sample_format() {
        SampleFormat::F32 => build_input::<f32>(&in_dev, &in_conf, engine, pending.clone(), ring.clone(), monitor_ring.clone(), failed.clone()),
        SampleFormat::I16 => build_input::<i16>(&in_dev, &in_conf, engine, pending.clone(), ring.clone(), monitor_ring.clone(), failed.clone()),
        SampleFormat::I32 => build_input::<i32>(&in_dev, &in_conf, engine, pending.clone(), ring.clone(), monitor_ring.clone(), failed.clone()),
        other => Err(format!("formato de amostra {other:?} do microfone não suportado")),
    }?;
    let out_stream = match out_cfg.sample_format() {
        SampleFormat::F32 => build_output::<f32>(&out_dev, &out_conf, ring.clone(), failed.clone()),
        SampleFormat::I16 => build_output::<i16>(&out_dev, &out_conf, ring.clone(), failed.clone()),
        SampleFormat::I32 => build_output::<i32>(&out_dev, &out_conf, ring.clone(), failed.clone()),
        other => Err(format!("formato de amostra {other:?} da saída não suportado")),
    }?;
    let monitor_stream = if let (Some((dev, cfg)), Some(monitor_ring)) = (monitor_dev.as_ref(), monitor_ring.clone()) {
        let conf: StreamConfig = cfg.config();
        let stream = match cfg.sample_format() {
            SampleFormat::F32 => build_output::<f32>(dev, &conf, monitor_ring, failed.clone()),
            SampleFormat::I16 => build_output::<i16>(dev, &conf, monitor_ring, failed.clone()),
            SampleFormat::I32 => build_output::<i32>(dev, &conf, monitor_ring, failed.clone()),
            other => Err(format!("formato de amostra {other:?} do monitoramento não suportado")),
        }?;
        Some(stream)
    } else { None };

    out_stream.play().map_err(|e| format!("iniciar a saída VB-CABLE: {e}"))?;
    if let Some(stream) = &monitor_stream {
        stream.play().map_err(|e| format!("iniciar o monitoramento: {e}"))?;
    }
    in_stream.play().map_err(|e| format!("iniciar o microfone: {e}"))?;

    if verbose {
        println!(
            "Blue VO!CE ativo: {} → {}  ({rate} Hz)",
            in_dev.name().unwrap_or_default(),
            out_dev.name().unwrap_or_default()
        );
        if let Some((dev, _)) = &monitor_dev {
            println!("monitoramento ativo: {}", dev.name().unwrap_or_default());
        }
        println!("use a outra ponta do cabo como microfone nos aplicativos");
    }

    let mut seen = modified(&opts.params_file);
    while !failed.load(Ordering::SeqCst) {
        sleep(POLL);
        let now = modified(&opts.params_file);
        if now != seen {
            seen = now;
            match new_instance(lib, rate, &load_params(&opts.params_file)) {
                Ok(m) => {
                    *lock(&pending) = Some(m);
                    if verbose {
                        println!("parâmetros recarregados");
                    }
                }
                Err(e) => eprintln!("logihub voice: {e}"),
            }
        }
    }
    drop(in_stream);
    drop(out_stream);
    drop(monitor_stream);
    Err("um dos dispositivos de áudio parou (fone desligado ou cabo removido)".into())
}

/// Roda até o processo ser encerrado. Só devolve erro se a DLL não puder ser usada.
pub fn run(opts: &Options, verbose: bool) -> Result<(), String> {
    let lib = Arc::new(WinDll::load(&opts.dll)?);
    // Confere já de início que é a DLL certa (o erro vem claro, antes de abrir qualquer áudio).
    new_instance(&lib, 48_000, &Params::default())?;

    let mut last_err = String::new();
    loop {
        if let Err(e) = session(opts, &lib, verbose) {
            if e != last_err {
                eprintln!("logihub voice: {e}");
                last_err = e;
            }
        } else {
            last_err.clear();
        }
        sleep(RETRY);
    }
}
