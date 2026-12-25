//! Memory placement policy for embedded engines (GPU / RAM / SSD).

/// How many model layers live on the GPU (Apple Metal).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GpuLayers {
    /// All layers on GPU (default on Apple Silicon).
    #[default]
    All,
    /// No GPU offload: CPU + unified memory only.
    None,
    /// A specific layer count (0 = none).
    Count(u32),
}

impl GpuLayers {
    /// llama.cpp `--n-gpu-layers` value.
    pub fn as_flag_value(&self) -> String {
        match self {
            GpuLayers::All => "99".to_string(),
            GpuLayers::None => "0".to_string(),
            GpuLayers::Count(count) => count.to_string(),
        }
    }
}

/// KV-cache storage quantization (W-X4): less cache memory at a small
/// quality cost; q8_0 is usually indistinguishable, q4_0 is aggressive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CacheType {
    /// Full-precision half floats (llama.cpp default).
    #[default]
    F16,
    /// 8-bit quantized cache.
    Q8_0,
    /// 4-bit quantized cache.
    Q4_0,
    /// TurboQuant 3-bit conversation cache (TurboQuant fork only).
    Turbo3,
    /// TurboQuant 4-bit conversation cache (TurboQuant fork only).
    Turbo4,
}

impl CacheType {
    /// llama.cpp `--cache-type-k` / `--cache-type-v` value.
    pub fn as_flag_value(&self) -> &'static str {
        match self {
            CacheType::F16 => "f16",
            CacheType::Q8_0 => "q8_0",
            CacheType::Q4_0 => "q4_0",
            CacheType::Turbo3 => "turbo3",
            CacheType::Turbo4 => "turbo4",
        }
    }

    /// Strata `--kv` conversation-memory format (Strata has no turbo KV:
    /// Turbo3/Turbo4 map to `q4_0` for Strata sidecars).
    pub fn as_strata_kv(&self) -> &'static str {
        match self {
            CacheType::F16 => "fp16",
            CacheType::Q8_0 => "int8",
            CacheType::Q4_0 => "q4_0",
            CacheType::Turbo3 | CacheType::Turbo4 => "q4_0",
        }
    }

    /// True for TurboQuant-specific KV formats only a fork engine supports.
    pub fn is_turbo(&self) -> bool {
        matches!(self, CacheType::Turbo3 | CacheType::Turbo4)
    }

    /// False when stock llama.cpp rejects the KV format with Unsupported cache type.
    pub fn is_stock_llamacpp_supported(&self) -> bool {
        !self.is_turbo()
    }
}

/// What memory holds what, and how much.
///
/// On Apple Silicon the GPU shares unified memory with RAM; the SSD tier is
/// reached through memory-mapping: untouched model pages stay on disk and are
/// paged in on demand. Disabling the map forces the whole model resident in RAM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryPlacement {
    /// Layer placement on the GPU.
    pub gpu_layers: GpuLayers,
    /// Context window in tokens (`-c`).
    pub context_tokens: u32,
    /// CPU threads for generation (`-t`).
    pub threads: u32,
    /// Pin the mapped model in RAM (`--mlock`): never page out, but needs the RAM.
    pub keep_in_ram: bool,
    /// Allow untouched weights to stay on SSD and page in on demand (mmap, default).
    /// `false` = `--no-mmap`: load the whole model into RAM up front.
    pub allow_ssd_spill: bool,
    /// KV-cache key quantization (`--cache-type-k`).
    pub cache_type_k: CacheType,
    /// KV-cache value quantization (`--cache-type-v`).
    pub cache_type_v: CacheType,
    /// Flash attention (`--flash-attn`): less cache memory and faster long contexts.
    pub flash_attention: bool,
    /// GPU cache in MiB for MoE experts kept in CPU RAM (`--moe-cache-mib`);
    /// 0 disables the cache (llama.cpp default).
    pub moe_cache_mib: u32,
    /// Keep MoE expert tensors in the CPU buffer (`--override-tensor
    /// '.*\.ffn_.*_exps\.=CPU'`): trades expert compute speed for memory.
    pub experts_in_ram: bool,
}

impl Default for MemoryPlacement {
    fn default() -> Self {
        Self {
            gpu_layers: GpuLayers::All,
            context_tokens: 8192,
            threads: 8,
            keep_in_ram: false,
            allow_ssd_spill: true,
            cache_type_k: CacheType::F16,
            cache_type_v: CacheType::F16,
            flash_attention: false,
            moe_cache_mib: 0,
            experts_in_ram: false,
        }
    }
}

impl MemoryPlacement {
    /// Balanced default: GPU all layers, SSD spill allowed, moderate context.
    pub fn balanced() -> Self {
        Self::default()
    }

    /// Keep everything fast: GPU layers + pinned in RAM, no SSD paging.
    pub fn full_performance() -> Self {
        Self {
            keep_in_ram: true,
            ..Self::default()
        }
    }

    /// Leave room for other work: fewer threads, smaller context, SSD spill on.
    pub fn leave_room_for_my_work() -> Self {
        Self {
            context_tokens: 4096,
            threads: 4,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_layer_flags_map_to_llamacpp() {
        assert_eq!(GpuLayers::All.as_flag_value(), "99");
        assert_eq!(GpuLayers::None.as_flag_value(), "0");
        assert_eq!(GpuLayers::Count(12).as_flag_value(), "12");
    }

    #[test]
    fn cache_type_flags_map_to_llamacpp() {
        assert_eq!(CacheType::F16.as_flag_value(), "f16");
        assert_eq!(CacheType::Q8_0.as_flag_value(), "q8_0");
        assert_eq!(CacheType::Q4_0.as_flag_value(), "q4_0");
    }

    #[test]
    fn turbo_cache_types_map_flags_and_strata_and_stock_support() {
        assert_eq!(CacheType::Turbo3.as_flag_value(), "turbo3");
        assert_eq!(CacheType::Turbo4.as_flag_value(), "turbo4");
        assert_eq!(CacheType::Turbo3.as_strata_kv(), "q4_0");
        assert_eq!(CacheType::Turbo4.as_strata_kv(), "q4_0");
        assert!(CacheType::Turbo3.is_turbo());
        assert!(CacheType::Turbo4.is_turbo());
        assert!(!CacheType::Turbo3.is_stock_llamacpp_supported());
        assert!(!CacheType::Turbo4.is_stock_llamacpp_supported());
        assert!(!CacheType::F16.is_turbo());
        assert!(CacheType::F16.is_stock_llamacpp_supported());
        assert!(CacheType::Q8_0.is_stock_llamacpp_supported());
    }

    #[test]
    fn cache_type_formats_map_to_strata() {
        assert_eq!(CacheType::F16.as_strata_kv(), "fp16");
        assert_eq!(CacheType::Q8_0.as_strata_kv(), "int8");
        assert_eq!(CacheType::Q4_0.as_strata_kv(), "q4_0");
    }

    #[test]
    fn presets_differ_in_their_knobs() {
        let balanced = MemoryPlacement::balanced();
        let full = MemoryPlacement::full_performance();
        let room = MemoryPlacement::leave_room_for_my_work();
        assert!(full.keep_in_ram && !balanced.keep_in_ram);
        assert!(room.threads < balanced.threads);
        assert!(room.context_tokens < balanced.context_tokens);
        assert!(balanced.allow_ssd_spill);
    }
}
