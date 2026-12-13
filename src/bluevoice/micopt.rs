//! DSP MicOpt (o Blue VO!CE 1) chamado direto da DLL do APO da Logitech.
//!
//! A DLL (`logi_audio_dts_studio_capture_apo.dll`, do G HUB) exporta o DSP em funções C:
//! `dts_micopt_get_sizes`, `_init`, `_set` e `_process`. É a mesma sequência que o APO faz em
//! `InitDTS`/`ProcessDTS` e que o LGHub reproduz no Linux (`bridge/micopt.c`):
//!
//! ```text
//! get_sizes(&state, &params, &temp, canais, bloco)
//! init(state, params, canais, bloco, taxa)
//! set(...) com os padrões do APO, depois com os parâmetros do usuário
//! process(state, params, temp, in[canais], out[canais])   // um bloco por vez
//! ```
//!
//! No Windows a DLL é carregada com `LoadLibraryW` (o `DllMain` e o runtime C dela rodam
//! normalmente). A DLL não é distribuída com este programa: ela vem do G HUB.

use std::alloc::{alloc_zeroed, dealloc, Layout};
use std::ffi::c_void;
use std::sync::Arc;

use super::engine::Dsp;
use super::params::{is_integer, Params, NOT_SENT, PARAMS};

// As funções da DLL usam a convenção x64 da Microsoft. No Windows é a "system"; no Linux
// x86-64 (só nos testes, com o loader do LGHub) é a "win64".
macro_rules! dll_fn_types {
    ($abi:literal) => {
        type GetSizesFn = unsafe extern $abi fn(*mut i32, *mut i32, *mut i32, u64, i32) -> i32;
        type InitFn = unsafe extern $abi fn(*mut c_void, *mut c_void, i32, i32, i32) -> i32;
        type SetFn = unsafe extern $abi fn(*mut c_void, *mut c_void, *const u8, *const c_void) -> i32;
        type ProcessFn =
            unsafe extern $abi fn(*mut c_void, *mut c_void, *mut c_void, *mut *mut f32, *mut *mut f32) -> i32;
    };
}

#[cfg(windows)]
dll_fn_types!("system");
#[cfg(all(not(windows), target_arch = "x86_64"))]
dll_fn_types!("win64");
// Outras plataformas só compilam (não carregam a DLL).
#[cfg(all(not(windows), not(target_arch = "x86_64")))]
dll_fn_types!("C");

/// De onde vêm as funções exportadas pela DLL.
pub trait Symbols: Send + Sync {
    fn symbol(&self, name: &str) -> Option<*const c_void>;
}

/// Tamanho do bloco do MicOpt para cada taxa de amostragem (`None` = não suportada).
pub fn block_for_rate(rate: u32) -> Option<usize> {
    match rate {
        44_100 | 48_000 => Some(256),
        88_200 | 96_000 => Some(512),
        176_400 | 192_000 => Some(1024),
        _ => None,
    }
}

/// Memória zerada e alinhada em 64 bytes (o DSP usa SIMD).
struct Aligned {
    ptr: *mut u8,
    layout: Layout,
}

impl Aligned {
    fn new(bytes: usize) -> Result<Aligned, String> {
        let size = (bytes.max(1) + 63) & !63;
        let layout = Layout::from_size_align(size, 64).map_err(|e| e.to_string())?;
        // SAFETY: `layout` tem tamanho > 0.
        let ptr = unsafe { alloc_zeroed(layout) };
        if ptr.is_null() {
            return Err("sem memória para o DSP".into());
        }
        Ok(Aligned { ptr, layout })
    }

    fn ptr<T>(&self) -> *mut T {
        self.ptr.cast()
    }
}

impl Drop for Aligned {
    fn drop(&mut self) {
        // SAFETY: veio de `alloc_zeroed` com este mesmo layout.
        unsafe { dealloc(self.ptr, self.layout) }
    }
}

/// Uma instância do MicOpt (mono).
pub struct Micopt {
    _lib: Arc<dyn Symbols>,
    set: SetFn,
    process: ProcessFn,
    state: Aligned,
    params: Aligned,
    temp: Aligned,
    /// O DSP pode escrever na entrada, então ele recebe cópias particulares. Como o APO, sempre
    /// recebe dois buffers de entrada e dois de saída, mesmo em mono (o segundo par é descarte).
    inp: [Aligned; 2],
    out: [Aligned; 2],
    in_ptrs: [*mut f32; 2],
    out_ptrs: [*mut f32; 2],
    block: usize,
    rate: u32,
}

// SAFETY: os ponteiros apontam para memória que só esta instância possui; a DLL não guarda
// estado por thread (o LGHub também usa instâncias em threads diferentes).
unsafe impl Send for Micopt {}

impl Micopt {
    /// Cria uma instância com os padrões do APO. Falha se a taxa não é suportada ou se a DLL não
    /// é a do Blue VO!CE.
    pub fn new(lib: Arc<dyn Symbols>, rate: u32) -> Result<Micopt, String> {
        let block = block_for_rate(rate).ok_or_else(|| {
            format!("o Blue VO!CE não suporta {rate} Hz (use 44100, 48000, 88200, 96000, 176400 ou 192000)")
        })?;
        let sym = |name: &str| {
            lib.symbol(name)
                .ok_or_else(|| format!("a DLL não exporta {name}: não é a do Blue VO!CE (logi_audio_dts_studio_capture_apo.dll)?"))
        };
        // SAFETY: os tipos de função são os da DLL (veja o cabeçalho do módulo).
        let (get_sizes, init, set, process) = unsafe {
            (
                std::mem::transmute::<*const c_void, GetSizesFn>(sym("dts_micopt_get_sizes")?),
                std::mem::transmute::<*const c_void, InitFn>(sym("dts_micopt_init")?),
                std::mem::transmute::<*const c_void, SetFn>(sym("dts_micopt_set")?),
                std::mem::transmute::<*const c_void, ProcessFn>(sym("dts_micopt_process")?),
            )
        };

        let (mut state_size, mut params_size, mut temp_size) = (0i32, 0i32, 0i32);
        // SAFETY: três ponteiros válidos para inteiros.
        let rc = unsafe { get_sizes(&mut state_size, &mut params_size, &mut temp_size, 1, block as i32) };
        if rc != 0 || state_size <= 0 || params_size <= 0 || temp_size < 0 {
            return Err(format!("dts_micopt_get_sizes falhou (código {rc})"));
        }
        let buf = block * std::mem::size_of::<f32>();
        let m = Micopt {
            _lib: lib,
            set,
            process,
            state: Aligned::new(state_size as usize)?,
            params: Aligned::new(params_size as usize)?,
            temp: Aligned::new(temp_size as usize)?,
            inp: [Aligned::new(buf)?, Aligned::new(buf)?],
            out: [Aligned::new(buf)?, Aligned::new(buf)?],
            in_ptrs: [std::ptr::null_mut(); 2],
            out_ptrs: [std::ptr::null_mut(); 2],
            block,
            rate,
        };
        let mut m = m;
        m.in_ptrs = [m.inp[0].ptr(), m.inp[1].ptr()];
        m.out_ptrs = [m.out[0].ptr(), m.out[1].ptr()];

        // SAFETY: buffers alocados acima com os tamanhos que a própria DLL pediu.
        let rc = unsafe { init(m.state.ptr(), m.params.ptr(), 1, block as i32, rate as i32) };
        if rc != 0 {
            return Err(format!("dts_micopt_init falhou (código {rc})"));
        }
        // Os padrões do APO entram sempre como float (é o que a rotina do APO faz; para as
        // chaves ".enable" os bits de 1.0f/0.0f valem como "ligado"/"desligado").
        for p in PARAMS {
            m.set_raw(p.name, &p.default as *const f32 as *const c_void);
        }
        Ok(m)
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    fn set_raw(&mut self, name: &str, value: *const c_void) -> i32 {
        let mut buf = [0u8; 64]; // a DLL compara até 64 bytes
        let n = name.len().min(63);
        buf[..n].copy_from_slice(&name.as_bytes()[..n]);
        // SAFETY: `buf` é uma string C de 64 bytes; `value` aponta para 4 bytes válidos.
        unsafe { (self.set)(self.state.ptr(), self.params.ptr(), buf.as_ptr(), value) }
    }

    /// Define um parâmetro pelo nome do APO. As chaves ".enable" vão como inteiro (o G HUB as
    /// guarda como VT_I4 e o DSP lê os bits como inteiro); o resto como float.
    pub fn set_param(&mut self, name: &str, value: f32) -> i32 {
        if is_integer(name) {
            let i = value as i32;
            self.set_raw(name, &i as *const i32 as *const c_void)
        } else {
            self.set_raw(name, &value as *const f32 as *const c_void)
        }
    }

    /// Aplica todos os parâmetros (em ordem alfabética, como o arquivo do LGHub).
    pub fn apply(&mut self, params: &Params) {
        for (name, value) in params.iter() {
            if NOT_SENT.contains(&name) {
                continue;
            }
            self.set_param(name, value);
        }
    }
}

impl Dsp for Micopt {
    fn block(&self) -> usize {
        self.block
    }

    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        assert!(input.len() == self.block && output.len() == self.block);
        // SAFETY: os buffers têm `block` floats; os vetores de ponteiros duram o mesmo que `self`.
        unsafe {
            std::ptr::copy_nonoverlapping(input.as_ptr(), self.in_ptrs[0], self.block);
            let rc = (self.process)(
                self.state.ptr(),
                self.params.ptr(),
                self.temp.ptr(),
                self.in_ptrs.as_mut_ptr(),
                self.out_ptrs.as_mut_ptr(),
            );
            if rc != 0 {
                // Não há o que fazer no meio do áudio: segue com o que o DSP escreveu.
                output.copy_from_slice(input);
                return;
            }
            std::ptr::copy_nonoverlapping(self.out_ptrs[0], output.as_mut_ptr(), self.block);
        }
    }
}

// --- carregar a DLL no Windows ---------------------------------------------------------

#[cfg(windows)]
mod win {
    use super::Symbols;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }

    /// A DLL do APO carregada no processo.
    pub struct WinDll(usize);

    impl WinDll {
        pub fn load(path: &Path) -> Result<WinDll, String> {
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            // SAFETY: `wide` termina em zero.
            let h = unsafe { LoadLibraryW(wide.as_ptr()) };
            if h.is_null() {
                return Err(format!("não consegui carregar {}: {}", path.display(), std::io::Error::last_os_error()));
            }
            Ok(WinDll(h as usize))
        }
    }

    impl Symbols for WinDll {
        fn symbol(&self, name: &str) -> Option<*const c_void> {
            let mut c = name.as_bytes().to_vec();
            c.push(0);
            // SAFETY: módulo válido enquanto `self` existir; `c` termina em zero.
            let p = unsafe { GetProcAddress(self.0 as *mut c_void, c.as_ptr()) };
            (!p.is_null()).then_some(p)
        }
    }

    impl Drop for WinDll {
        fn drop(&mut self) {
            // SAFETY: handle devolvido por LoadLibraryW.
            unsafe {
                FreeLibrary(self.0 as *mut c_void);
            }
        }
    }
}

#[cfg(windows)]
pub use win::WinDll;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // DSP de mentira com as mesmas assinaturas da DLL, para conferir como o wrapper a chama.
    #[derive(Default)]
    struct Log {
        sets: Vec<(String, [u8; 4])>,
        init: Option<(i32, i32, i32)>,
        sizes_args: Option<(u64, i32)>,
        misaligned: bool,
    }

    static LOG: Mutex<Log> = Mutex::new(Log { sets: Vec::new(), init: None, sizes_args: None, misaligned: false });
    // Os testes que usam o log rodam um de cada vez.
    static SERIAL: Mutex<()> = Mutex::new(());

    macro_rules! mock_fns {
        ($abi:literal) => {
            unsafe extern $abi fn m_sizes(s: *mut i32, p: *mut i32, t: *mut i32, ch: u64, block: i32) -> i32 {
                *s = 4096;
                *p = 1024;
                *t = 2048;
                LOG.lock().unwrap().sizes_args = Some((ch, block));
                0
            }
            unsafe extern $abi fn m_init(s: *mut c_void, p: *mut c_void, ch: i32, block: i32, rate: i32) -> i32 {
                let mut l = LOG.lock().unwrap();
                l.init = Some((ch, block, rate));
                l.misaligned |= (s as usize) % 64 != 0 || (p as usize) % 64 != 0;
                0
            }
            unsafe extern $abi fn m_set(_s: *mut c_void, _p: *mut c_void, name: *const u8, v: *const c_void) -> i32 {
                let n = std::slice::from_raw_parts(name, 64);
                let end = n.iter().position(|b| *b == 0).unwrap();
                let mut bytes = [0u8; 4];
                std::ptr::copy_nonoverlapping(v as *const u8, bytes.as_mut_ptr(), 4);
                LOG.lock().unwrap().sets.push((String::from_utf8(n[..end].to_vec()).unwrap(), bytes));
                0
            }
            // y = 2 * x no canal 0; o canal 1 de saída recebe lixo (descarte).
            unsafe extern $abi fn m_process(
                _s: *mut c_void,
                _p: *mut c_void,
                _t: *mut c_void,
                inp: *mut *mut f32,
                out: *mut *mut f32,
            ) -> i32 {
                let (i0, o0, o1) = (*inp, *out, *out.add(1));
                for k in 0..256 {
                    *o0.add(k) = *i0.add(k) * 2.0;
                    *o1.add(k) = 99.0;
                }
                0
            }
        };
    }

    #[cfg(windows)]
    mock_fns!("system");
    #[cfg(all(not(windows), target_arch = "x86_64"))]
    mock_fns!("win64");
    #[cfg(all(not(windows), not(target_arch = "x86_64")))]
    mock_fns!("C");

    struct MockLib;
    impl Symbols for MockLib {
        fn symbol(&self, name: &str) -> Option<*const c_void> {
            Some(match name {
                "dts_micopt_get_sizes" => m_sizes as *const c_void,
                "dts_micopt_init" => m_init as *const c_void,
                "dts_micopt_set" => m_set as *const c_void,
                "dts_micopt_process" => m_process as *const c_void,
                _ => return None,
            })
        }
    }

    struct EmptyLib;
    impl Symbols for EmptyLib {
        fn symbol(&self, _: &str) -> Option<*const c_void> {
            None
        }
    }

    fn reset() {
        *LOG.lock().unwrap() = Log::default();
    }

    #[test]
    fn rates_and_blocks() {
        assert_eq!(block_for_rate(48_000), Some(256));
        assert_eq!(block_for_rate(44_100), Some(256));
        assert_eq!(block_for_rate(96_000), Some(512));
        assert_eq!(block_for_rate(192_000), Some(1024));
        assert_eq!(block_for_rate(32_000), None);
    }

    #[test]
    fn rejects_unsupported_rate_and_wrong_dll() {
        let e = Micopt::new(Arc::new(MockLib), 32_000).err().unwrap();
        assert!(e.contains("32000"));
        let e = Micopt::new(Arc::new(EmptyLib), 48_000).err().unwrap();
        assert!(e.contains("dts_micopt_get_sizes"));
    }

    #[test]
    fn init_sequence_and_defaults_like_the_apo() {
        let _g = SERIAL.lock().unwrap();
        reset();
        let m = Micopt::new(Arc::new(MockLib), 48_000).unwrap();
        assert_eq!(m.block(), 256);
        assert_eq!(m.rate(), 48_000);
        let l = LOG.lock().unwrap();
        assert_eq!(l.sizes_args, Some((1, 256)), "1 canal, bloco de 256");
        assert_eq!(l.init, Some((1, 256, 48_000)));
        assert!(!l.misaligned, "estado e parâmetros alinhados em 64 bytes");
        // um set por parâmetro, na ordem da tabela, todos como float
        assert_eq!(l.sets.len(), PARAMS.len());
        assert_eq!(l.sets[0].0, "micopt.enable");
        assert_eq!(l.sets[0].1, 1.0f32.to_ne_bytes());
        let comp = l.sets.iter().find(|s| s.0 == "comp.thresh").unwrap();
        assert_eq!(comp.1, (-20.0f32).to_ne_bytes());
    }

    #[test]
    fn enable_keys_go_as_integers_and_the_rest_as_floats() {
        let _g = SERIAL.lock().unwrap();
        let mut m = Micopt::new(Arc::new(MockLib), 48_000).unwrap();
        reset();
        let mut p = Params::default();
        p.set_ui("dpop.freq", 90.0).unwrap();
        p.set("dpop.enable", 1.0).unwrap();
        p.set_ui("lim.boost", -2.0).unwrap();
        m.apply(&p);
        let l = LOG.lock().unwrap();
        let get = |n: &str| l.sets.iter().find(|s| s.0 == n).unwrap().1;
        assert_eq!(get("dpop.enable"), 1i32.to_ne_bytes(), "inteiro, não 1.0f32");
        assert_eq!(get("dpop.freq"), 90.0f32.to_ne_bytes());
        assert_eq!(f32::from_ne_bytes(get("lim.boost")), p.get("lim.boost").unwrap());
        assert!(!l.sets.iter().any(|s| s.0 == "micopt.balance" || s.0 == "micopt.meter_enable"));
        // ordem alfabética, como o arquivo do LGHub
        let names: Vec<&String> = l.sets.iter().map(|s| &s.0).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
    }

    #[test]
    fn process_uses_channel_zero_and_ignores_scratch() {
        let _g = SERIAL.lock().unwrap();
        let mut m = Micopt::new(Arc::new(MockLib), 48_000).unwrap();
        let input: Vec<f32> = (0..256).map(|i| i as f32).collect();
        let mut out = vec![0.0f32; 256];
        m.process(&input, &mut out);
        for (i, v) in out.iter().enumerate() {
            assert_eq!(*v, i as f32 * 2.0);
        }
    }

    #[test]
    fn works_inside_the_engine() {
        use super::super::engine::Engine;
        let _g = SERIAL.lock().unwrap();
        let mut e = Engine::new(Micopt::new(Arc::new(MockLib), 48_000).unwrap());
        let mut out = Vec::new();
        e.push(&vec![0.25; 600], &mut out);
        assert_eq!(out.len(), 512);
        assert!(out.iter().all(|v| *v == 0.5));
    }
}
