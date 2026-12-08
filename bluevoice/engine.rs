//! Motor de blocos do Blue VO!CE.
//!
//! O MicOpt só processa blocos fixos (256 amostras a 44,1/48 kHz). O motor recebe áudio em
//! pedaços de qualquer tamanho, junta em blocos, processa e devolve os blocos prontos.
//! Para trocar os parâmetros sem estalo, uma instância nova do DSP é aquecida com o áudio ao
//! vivo e depois entra por crossfade — o mesmo esquema do `bluevoice-bridge` do LGHub.
//!
//! O motor é genérico em [`Dsp`], então é testado sem a DLL.

/// Blocos em que a instância nova só "ouve" para convergir os filtros (~100 ms a 48 kHz).
const WARMUP_BLOCKS: usize = 19;
/// Duração do crossfade, em blocos (~30 ms a 48 kHz).
const XFADE_BLOCKS: usize = 6;

/// Um processador mono de blocos fixos.
pub trait Dsp {
    /// Tamanho do bloco, em amostras.
    fn block(&self) -> usize;
    /// Processa exatamente `block()` amostras.
    fn process(&mut self, input: &[f32], output: &mut [f32]);
}

pub struct Engine<D: Dsp> {
    current: D,
    /// Instância em aquecimento/crossfade.
    next: Option<D>,
    next_age: usize,
    /// Chegou outra enquanto `next` estava em andamento: entra depois (a mais nova vence).
    queued: Option<D>,
    block: usize,
    acc: Vec<f32>,
    blk_in: Vec<f32>,
    blk_out: Vec<f32>,
    blk_next: Vec<f32>,
}

impl<D: Dsp> Engine<D> {
    pub fn new(dsp: D) -> Self {
        let block = dsp.block();
        Engine {
            current: dsp,
            next: None,
            next_age: 0,
            queued: None,
            block,
            acc: Vec::with_capacity(block * 64),
            blk_in: vec![0.0; block],
            blk_out: vec![0.0; block],
            blk_next: vec![0.0; block],
        }
    }

    pub fn block(&self) -> usize {
        self.block
    }

    /// Entrega uma instância nova (parâmetros novos). Com o mesmo tamanho de bloco entra por
    /// crossfade; com outro (mudou a taxa de amostragem) troca na hora e recomeça a fila.
    pub fn install(&mut self, dsp: D) {
        if dsp.block() != self.block {
            self.block = dsp.block();
            self.current = dsp;
            self.next = None;
            self.queued = None;
            self.acc.clear();
            self.blk_in = vec![0.0; self.block];
            self.blk_out = vec![0.0; self.block];
            self.blk_next = vec![0.0; self.block];
        } else if self.next.is_none() {
            self.next = Some(dsp);
            self.next_age = 0;
        } else {
            self.queued = Some(dsp);
        }
    }

    /// Aceita `input` e acrescenta a `out` todos os blocos que ficaram completos. O que sobra
    /// (menos de um bloco) espera a próxima chamada.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.acc.extend_from_slice(input);
        let b = self.block;
        let mut off = 0;
        while self.acc.len() - off >= b {
            self.blk_in.copy_from_slice(&self.acc[off..off + b]);
            self.process_block();
            out.extend_from_slice(&self.blk_out);
            off += b;
        }
        self.acc.drain(..off);
    }

    fn process_block(&mut self) {
        let b = self.block;
        self.current.process(&self.blk_in, &mut self.blk_out);
        if self.next.is_none() {
            if let Some(q) = self.queued.take() {
                self.next = Some(q);
                self.next_age = 0;
            }
        }
        let Some(next) = self.next.as_mut() else { return };
        next.process(&self.blk_in, &mut self.blk_next);
        let mut finished = false;
        if self.next_age >= WARMUP_BLOCKS {
            let k = self.next_age - WARMUP_BLOCKS;
            let span = (XFADE_BLOCKS * b) as f32;
            for i in 0..b {
                let g = (k * b + i) as f32 / span;
                self.blk_out[i] = (1.0 - g) * self.blk_out[i] + g * self.blk_next[i];
            }
            finished = k + 1 >= XFADE_BLOCKS;
        }
        self.next_age += 1;
        if finished {
            if let Some(n) = self.next.take() {
                self.current = n;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Multiplica por um ganho; `block` configurável.
    struct Gain {
        g: f32,
        block: usize,
    }

    impl Dsp for Gain {
        fn block(&self) -> usize {
            self.block
        }
        fn process(&mut self, input: &[f32], output: &mut [f32]) {
            assert_eq!(input.len(), self.block);
            assert_eq!(output.len(), self.block);
            for (o, i) in output.iter_mut().zip(input) {
                *o = i * self.g;
            }
        }
    }

    fn gain(g: f32) -> Gain {
        Gain { g, block: 256 }
    }

    #[test]
    fn regroups_arbitrary_chunks_into_blocks() {
        let mut e = Engine::new(gain(0.5));
        let mut out = Vec::new();
        let input: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        for chunk in input.chunks(97) {
            e.push(chunk, &mut out);
        }
        assert_eq!(out.len(), 3 * 256, "só blocos completos saem");
        for (i, v) in out.iter().enumerate() {
            assert_eq!(*v, i as f32 * 0.5, "amostra {i}: ordem preservada");
        }
        // o resto (232) sai quando completar o bloco
        e.push(&[0.0; 24], &mut out);
        assert_eq!(out.len(), 4 * 256);
    }

    #[test]
    fn no_output_until_a_full_block() {
        let mut e = Engine::new(gain(1.0));
        let mut out = Vec::new();
        e.push(&[0.0; 255], &mut out);
        assert!(out.is_empty());
        e.push(&[0.0; 1], &mut out);
        assert_eq!(out.len(), 256);
    }

    #[test]
    fn new_instance_warms_up_then_crossfades_without_jumps() {
        let mut e = Engine::new(gain(1.0));
        let mut out = Vec::new();
        let ones = vec![1.0f32; 256];
        for _ in 0..5 {
            e.push(&ones, &mut out);
        }
        e.install(gain(3.0));
        out.clear();
        for _ in 0..40 {
            e.push(&ones, &mut out);
        }
        let blocks: Vec<&[f32]> = out.chunks(256).collect();
        // aquecimento: continua com o ganho antigo
        for b in &blocks[..WARMUP_BLOCKS] {
            assert!(b.iter().all(|v| *v == 1.0));
        }
        // crossfade: sobe de forma monótona, sem saltos grandes entre amostras
        let fade: Vec<f32> = blocks[WARMUP_BLOCKS..WARMUP_BLOCKS + XFADE_BLOCKS].concat();
        assert!(fade.windows(2).all(|w| w[1] >= w[0] && w[1] - w[0] < 0.01), "rampa suave");
        assert!(fade[0] < 1.01 && *fade.last().unwrap() > 2.99);
        // depois: só o ganho novo
        for b in &blocks[WARMUP_BLOCKS + XFADE_BLOCKS..] {
            assert!(b.iter().all(|v| *v == 3.0));
        }
    }

    #[test]
    fn latest_queued_instance_wins_and_waits_for_the_fade() {
        let mut e = Engine::new(gain(1.0));
        let mut out = Vec::new();
        let ones = vec![1.0f32; 256];
        e.install(gain(2.0));
        e.push(&ones, &mut out); // 2.0 começa a aquecer
        e.install(gain(5.0)); // entra na fila
        e.install(gain(7.0)); // substitui a da fila
        out.clear();
        for _ in 0..80 {
            e.push(&ones, &mut out);
        }
        let last = out[out.len() - 1];
        assert_eq!(last, 7.0, "a mais nova vence");
        assert!(!out.iter().any(|v| (*v - 5.0).abs() < 1e-6), "a substituída nunca toca");
        // passou por 2.0 antes
        assert!(out.contains(&2.0));
    }

    #[test]
    fn different_block_size_replaces_at_once() {
        let mut e = Engine::new(gain(1.0));
        let mut out = Vec::new();
        e.push(&[1.0; 100], &mut out); // sobra no acumulador
        e.install(Gain { g: 2.0, block: 512 });
        assert_eq!(e.block(), 512);
        e.push(&[1.0; 511], &mut out);
        assert!(out.is_empty(), "o resto antigo foi descartado");
        e.push(&[1.0; 1], &mut out);
        assert_eq!(out.len(), 512);
        assert!(out.iter().all(|v| *v == 2.0));
    }
}
