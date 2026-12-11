//! Graphics memory per program, from the NVIDIA management library (the one `sample/gpu.rs` loads).
//! Behind a small trait so tests use a fake. Other cards: no answer, and the column stays hidden.

use std::collections::HashMap;
use std::time::{Duration, Instant};

pub trait GpuProcs: Send {
    /// Bytes of graphics memory per process id, or `None` when the card or library cannot say.
    fn read(&mut self) -> Option<HashMap<u32, u64>>;
}

const RETRY_EVERY: Duration = Duration::from_secs(30);

pub struct NvmlProcs {
    nvml: Option<nvml_wrapper::Nvml>,
    next_try: Option<Instant>,
}

impl NvmlProcs {
    pub fn new() -> Self {
        Self { nvml: None, next_try: None }
    }

    fn read_cards(nvml: &nvml_wrapper::Nvml) -> Result<HashMap<u32, u64>, nvml_wrapper::error::NvmlError> {
        use nvml_wrapper::enums::device::UsedGpuMemory;
        let mut out: HashMap<u32, u64> = HashMap::new();
        for i in 0..nvml.device_count()? {
            let d = nvml.device_by_index(i)?;
            // A program may be listed as both graphics and compute: take the larger figure, once per card.
            let mut card: HashMap<u32, u64> = HashMap::new();
            for list in [d.running_graphics_processes(), d.running_compute_processes()] {
                for p in list.unwrap_or_default() {
                    if let UsedGpuMemory::Used(b) = p.used_gpu_memory {
                        let e = card.entry(p.pid).or_insert(0);
                        *e = (*e).max(b);
                    }
                }
            }
            for (pid, b) in card {
                *out.entry(pid).or_insert(0) += b;
            }
        }
        Ok(out)
    }
}

impl Default for NvmlProcs {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuProcs for NvmlProcs {
    fn read(&mut self) -> Option<HashMap<u32, u64>> {
        if self.nvml.is_none() {
            if self.next_try.is_some_and(|t| Instant::now() < t) {
                return None;
            }
            self.next_try = Some(Instant::now() + RETRY_EVERY);
            self.nvml = nvml_wrapper::Nvml::init().ok();
        }
        let nvml = self.nvml.as_ref()?;
        match Self::read_cards(nvml) {
            Ok(m) => Some(m),
            Err(_) => {
                self.nvml = None;
                None
            }
        }
    }
}
