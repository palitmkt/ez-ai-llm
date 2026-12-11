//! Typed portable launch settings. Only catalog IDs are used as path components.
//! Tier files live at `models/<model>/.ez-presets/<variant>/<tier>gb/params.ini`;
//! the first verified download records `default-tier` in the variant directory.
//! Neither a catalog refresh nor GGUF deletion rewrites these files.
use super::{Backend, FileRole, GpuMemory, Hardware, Model, Reply, Variant, fault, plain_path};
use ez_ai_llm_core::catalog::{LaunchParams, VramPreset};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const GIB: u64 = 1 << 30;
const MAX_BYTES: u64 = 4096;
const INI: &str = "params.ini";
const DEFAULT: &str = "default-tier";
const LAST_CONTEXT: &str = "last-context";

#[derive(serde::Serialize)]
pub(super) struct PresetRow {
    vram_gb: u32,
    variant_id: String,
    min_ram_gb: u32,
    context: u32,
    last_context: Option<u32>,
    matches_hardware: bool,
    is_default: bool,
}

pub(super) fn allows_backend(preset: &VramPreset, backend: Backend) -> bool {
    let name = match backend {
        Backend::Cuda => "cuda",
        Backend::Vulkan => "vulkan",
        Backend::Cpu => return false,
    };
    preset.backends.iter().any(|b| b == name)
}

fn matches(preset: &VramPreset, hw: Option<&Hardware>, backend: Backend) -> bool {
    let Some(hw) = hw.filter(|_| allows_backend(preset, backend)) else {
        return false;
    };
    let mut adapters = hw.gpus.iter().filter(|gpu| match backend {
        Backend::Cuda => gpu.support.cuda,
        Backend::Vulkan => gpu.support.vulkan,
        Backend::Cpu => false,
    });
    let Some(gpu) = adapters.next() else {
        return false;
    };
    // We don't pin an engine device, so multiple eligible adapters are ambiguous.
    // Allow up to 256 MiB below nominal for vendor/driver reservations, not a whole tier.
    adapters.next().is_none()
        && gpu.memory == GpuMemory::Dedicated
        && gpu.dedicated_capacity_bytes != 0
        && gpu.dedicated_capacity_bytes.saturating_add(GIB / 4) >= u64::from(preset.vram_gb) * GIB
        && hw.ram.available_bytes >= u64::from(preset.min_ram_gb) * GIB
}

pub(super) fn rows(
    root: &Path,
    model: &Model,
    hw: Option<&Hardware>,
    backend: Option<Backend>,
) -> Vec<PresetRow> {
    model
        .vram_presets
        .iter()
        .filter_map(|preset| {
            let variant = model.variant(&preset.variant_id)?;
            // A bad INI must not hide the model or stop overview; launch validates it strictly.
            let context = read_params(root, model, variant, Some(preset.vram_gb))
                .ok()
                .flatten()
                .map_or(preset.params.ctx_size, |params| params.ctx_size);
            Some(PresetRow {
                vram_gb: preset.vram_gb,
                variant_id: preset.variant_id.clone(),
                min_ram_gb: preset.min_ram_gb,
                context,
                last_context: last_context(root, model, variant, Some(preset.vram_gb)),
                matches_hardware: backend.is_some_and(|b| matches(preset, hw, b)),
                is_default: default_tier(root, model, variant).ok().flatten()
                    == Some(preset.vram_gb),
            })
        })
        .collect()
}

pub(super) fn choose<'a>(
    root: &Path,
    model: &'a Model,
    variant: &Variant,
    tier: Option<u32>,
    download: bool,
) -> Reply<Option<&'a VramPreset>> {
    let find = |tier| {
        model
            .vram_preset(tier)
            .filter(|p| p.variant_id == variant.id)
    };
    if let Some(tier) = tier {
        return find(tier).map(Some).ok_or_else(|| fault("selection", ""));
    }
    if download {
        return if model.vram_presets.is_empty() {
            Ok(None)
        } else {
            Err(fault("selection", ""))
        };
    }
    let fallback = model
        .vram_presets
        .iter()
        .filter(|p| p.variant_id == variant.id)
        .min_by_key(|p| p.vram_gb);
    if fallback.is_none() {
        return Ok(None);
    }
    Ok(default_tier(root, model, variant)
        .map_err(params_fault)?
        .and_then(find)
        .or(fallback))
}

fn params_fault(e: io::Error) -> super::Fault {
    fault("params_invalid", e)
}

pub(super) fn launch_params(
    root: &Path,
    model: &Model,
    variant: &Variant,
    preset: Option<&VramPreset>,
) -> Reply<Option<LaunchParams>> {
    match preset {
        Some(p) => materialize(root, model, variant, p).map(Some),
        None => read_params(root, model, variant, None),
    }
    .map_err(params_fault)
}

pub(super) fn prepare_download(
    root: &Path,
    model: &Model,
    variant: &Variant,
    preset: &VramPreset,
) -> Reply<()> {
    materialize(root, model, variant, preset).map_err(params_fault)?;
    // Preflight the marker before a potentially long transfer.
    default_tier(root, model, variant).map_err(params_fault)?;
    Ok(())
}

pub(super) fn remember_download(
    root: &Path,
    model: &Model,
    variant: &Variant,
    preset: &VramPreset,
) -> Reply<()> {
    let result = (|| {
        let dir = directory(root, model, variant, None, false)?
            .ok_or_else(|| invalid("missing preset directory"))?;
        let path = dir.path.join(DEFAULT);
        if read_text(&path)?.is_none() {
            publish(&path, &format!("{}\n", preset.vram_gb))?;
        }
        read_text(&path)?
            .ok_or_else(|| invalid("missing default tier marker"))
            .and_then(|s| number(s.trim()))?;
        Ok(())
    })();
    result.map_err(params_fault)
}

fn default_tier(root: &Path, model: &Model, variant: &Variant) -> io::Result<Option<u32>> {
    let Some(dir) = directory(root, model, variant, None, false)? else {
        return Ok(None);
    };
    read_text(&dir.path.join(DEFAULT))?
        .map(|text| number(text.trim()))
        .transpose()
}

fn read_params(
    root: &Path,
    model: &Model,
    variant: &Variant,
    tier: Option<u32>,
) -> io::Result<Option<LaunchParams>> {
    let Some(dir) = directory(root, model, variant, tier, false)? else {
        return Ok(None);
    };
    read_text(&dir.path.join(INI))?
        .map(|text| parse_for(&text, model, variant))
        .transpose()
}

pub(super) fn last_context(
    root: &Path,
    model: &Model,
    variant: &Variant,
    tier: Option<u32>,
) -> Option<u32> {
    let dir = directory(root, model, variant, tier, false).ok()??;
    let text = read_text(&dir.path.join(LAST_CONTEXT)).ok()??;
    number(text.trim()).ok().filter(|&n| n > 0)
}

pub(super) fn remember_context(
    root: &Path,
    model: &Model,
    variant: &Variant,
    tier: Option<u32>,
    context: u32,
) -> io::Result<()> {
    let dir = directory(root, model, variant, tier, true)?
        .ok_or_else(|| invalid("missing preset directory"))?;
    let path = dir.path.join(LAST_CONTEXT);
    match plain_path(&path, false) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let mut staged = tempfile::NamedTempFile::new_in(&dir.path)?;
    writeln!(staged, "{context}")?;
    staged.as_file().sync_all()?;
    staged.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn materialize(
    root: &Path,
    model: &Model,
    variant: &Variant,
    preset: &VramPreset,
) -> io::Result<LaunchParams> {
    let dir = directory(root, model, variant, Some(preset.vram_gb), true)?
        .ok_or_else(|| invalid("missing preset directory"))?;
    let path = dir.path.join(INI);
    if let Some(text) = read_text(&path)? {
        return parse_for(&text, model, variant);
    }
    let generated = render(&preset.params, has_mtp(variant));
    parse_for(&generated, model, variant)?;
    publish(&path, &generated)?;
    // Re-read the winner if a hand edit arrived during creation.
    parse_for(
        &read_text(&path)?.ok_or_else(|| invalid("missing params.ini"))?,
        model,
        variant,
    )
}

// Keep settings outside the catalog's GGUF namespace. Without a preset, an
// optional hand-written INI lives directly under the variant directory.
struct Directory {
    path: PathBuf,
    #[cfg(windows)]
    _pins: Vec<File>,
}

fn directory(
    root: &Path,
    model: &Model,
    variant: &Variant,
    tier: Option<u32>,
    create: bool,
) -> io::Result<Option<Directory>> {
    let mut dir = Directory {
        path: root.to_owned(),
        #[cfg(windows)]
        _pins: Vec::new(),
    };
    let tier = tier.map(|n| format!("{n}gb"));
    for part in [
        "",
        "models",
        model.id.as_str(),
        ".ez-presets",
        variant.id.as_str(),
    ]
    .into_iter()
    .chain(tier.as_deref())
    {
        if !part.is_empty() {
            dir.path.push(part);
        }
        if create && !part.is_empty() {
            match fs::create_dir(&dir.path) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
        }
        match plain_path(&dir.path, true) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound && !create => return Ok(None),
            Err(e) => return Err(e),
        }
        #[cfg(windows)]
        dir._pins.push(open_windows(&dir.path, true)?);
    }
    Ok(Some(dir))
}

#[cfg(windows)]
fn open_windows(path: &Path, directory: bool) -> io::Result<File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const FILE_SHARE_READ_WRITE: u32 = 3; // Pin ancestors against rename/delete.
    let mut opts = File::options();
    opts.share_mode(FILE_SHARE_READ_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
    if directory {
        opts.access_mode(FILE_READ_ATTRIBUTES);
    } else {
        opts.read(true);
    }
    let file = opts.open(path)?;
    let meta = file.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        }
    {
        return Err(invalid("not a regular portable path"));
    }
    Ok(file)
}

fn read_text(path: &Path) -> io::Result<Option<String>> {
    match plain_path(path, false) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    #[cfg(windows)]
    let file = open_windows(path, false)?;
    #[cfg(not(windows))]
    let file = File::open(path)?;
    let mut data = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_BYTES {
        return Err(invalid("preset settings exceed 4 KiB"));
    }
    String::from_utf8(data)
        .map(Some)
        .map_err(|_| invalid("preset settings are not UTF-8"))
}

fn publish(path: &Path, text: &str) -> io::Result<()> {
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().expect("preset parent"))?;
    staged.write_all(text.as_bytes())?;
    staged.as_file().sync_all()?;
    match staged.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e.error),
    }
}

fn has_mtp(variant: &Variant) -> bool {
    variant.mtp_embedded || variant.files.iter().any(|file| file.role == FileRole::Mtp)
}

fn parse_for(text: &str, model: &Model, variant: &Variant) -> io::Result<LaunchParams> {
    parse(
        text,
        has_mtp(variant),
        variant
            .files
            .iter()
            .any(|file| file.role == FileRole::Mmproj),
        model.max_context.filter(|&n| n > 0),
    )
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn number(value: &str) -> io::Result<u32> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid("expected an unsigned integer"));
    }
    value
        .parse()
        .map_err(|_| invalid("expected an unsigned integer"))
}

fn parse(
    data: &str,
    mtp: bool,
    projector: bool,
    max_context: Option<u32>,
) -> io::Result<LaunchParams> {
    let data = data.strip_prefix('\u{feff}').unwrap_or(data);
    let mut params = LaunchParams {
        ctx_size: 0,
        gpu_layers: None,
        fit_target_mib: None,
        spec_draft_n_max: None,
        image_min_tokens: None,
    };
    let mut seen = HashSet::new();
    for line in data.lines() {
        let line = line.split(['#', ';']).next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| invalid("expected key = value"))?;
        let key = key.trim();
        let value = value.trim();
        if !seen.insert(key) {
            return Err(invalid("duplicate setting"));
        }
        match key {
            "ctx-size" => params.ctx_size = number(value)?,
            "gpu-layers" => params.gpu_layers = Some(number(value)?),
            "fit-target" => params.fit_target_mib = Some(number(value)?),
            "spec-draft-n-max" if mtp => params.spec_draft_n_max = Some(number(value)?),
            "image-min-tokens" if projector => params.image_min_tokens = Some(number(value)?),
            // Verified asset metadata, not the INI, enables MTP. Removing this line cannot disable it.
            "spec-type" if mtp && value == "draft-mtp" => (),
            _ => return Err(invalid("unknown or incompatible setting")),
        }
    }
    if !params.validate() || max_context.is_some_and(|max| params.ctx_size > max) {
        return Err(invalid("missing or out-of-range launch settings"));
    }
    Ok(params)
}

fn render(params: &LaunchParams, mtp: bool) -> String {
    use std::fmt::Write;
    let mut text = String::from(
        "# ez-ai-llm preset parameters\r\n# Hand edits are preserved; unknown keys are rejected.\r\n",
    );
    if mtp {
        text.push_str("spec-type = draft-mtp\r\n");
    }
    for (key, value) in [
        ("ctx-size", Some(params.ctx_size)),
        ("gpu-layers", params.gpu_layers),
        ("fit-target", params.fit_target_mib),
        ("spec-draft-n-max", params.spec_draft_n_max),
        ("image-min-tokens", params.image_min_tokens),
    ] {
        if let Some(value) = value {
            let _ = write!(text, "{key} = {value}\r\n");
        }
    }
    text
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use ez_ai_llm_core::{
        catalog::Catalog,
        engine::GpuSupport,
        hardware::{Gpu, Ram},
    };

    pub(in super::super::super) const FIXTURE: &str = r#"{"schema_version":1,"models":[{
            "id":"fixture","display_name":"Test","repo":"test/fixture",
            "repo_revision":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "capabilities":{"chat":true},"max_context":16384,
            "variants":[
                {"id":"Q4","name":"Q4","quantization":"Q4","total_size_bytes":4,"files":[
                    {"role":"model","path":"weight.gguf","size_bytes":4,
                    "url":"https://huggingface.co/test/fixture/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/weight.gguf",
                    "sha256":"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"}]},
                {"id":"Q8","name":"Q8","quantization":"Q8","total_size_bytes":4,"files":[
                    {"role":"model","path":"other.gguf","size_bytes":4,
                    "url":"https://huggingface.co/test/fixture/resolve/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/other.gguf",
                    "sha256":"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"}]}
            ],"vram_presets":[
                {"vram_gb":12,"variant_id":"Q4","min_ram_gb":16,"backends":["cuda","vulkan"],"params":{"ctx_size":2048,"gpu_layers":12}},
                {"vram_gb":16,"variant_id":"Q4","min_ram_gb":12,"backends":["cuda","vulkan"],"params":{"ctx_size":8192,"fit_target_mib":1024}}
            ]}]}"#;

    fn fixture_catalog() -> Catalog {
        Catalog::parse(FIXTURE).unwrap()
    }

    #[test]
    fn last_context_round_trips_per_variant_and_tier_without_rewriting_ini() {
        let root = tempfile::tempdir().unwrap();
        let catalog = fixture_catalog();
        let model = &catalog.models()[0];
        let q4 = model.variant("Q4").unwrap();
        let q8 = model.variant("Q8").unwrap();
        let preset = model.vram_preset(12).unwrap();
        let path = directory(root.path(), model, q4, Some(12), true)
            .unwrap()
            .unwrap()
            .path;
        let params = materialize(root.path(), model, q4, preset).unwrap();
        assert_eq!(params.ctx_size, 2048);
        assert_eq!(last_context(root.path(), model, q4, Some(12)), None);
        remember_context(root.path(), model, q4, Some(12), 4096).unwrap();
        remember_context(root.path(), model, q4, Some(12), 8192).unwrap();
        assert_eq!(last_context(root.path(), model, q4, Some(12)), Some(8192));
        assert_eq!(last_context(root.path(), model, q4, Some(16)), None);
        assert_eq!(last_context(root.path(), model, q8, None), None);
        assert_eq!(materialize(root.path(), model, q4, preset).unwrap(), params);
        fs::write(path.join(LAST_CONTEXT), "invalid").unwrap();
        assert_eq!(last_context(root.path(), model, q4, Some(12)), None);
    }

    #[test]
    fn two_tiers_share_weights_keep_hand_edits_and_remember_first_download() {
        let root = tempfile::tempdir().unwrap();
        let catalog = fixture_catalog();
        let model = catalog.model("fixture").unwrap();
        let variant = model.variant("Q4").unwrap();
        let first = model.vram_preset(12).unwrap();
        let next = model.vram_preset(16).unwrap();
        let folder = root.path().join("models/fixture/.ez-presets/Q4");
        let first_ini = folder.join("12gb/params.ini");
        let next_ini = folder.join("16gb/params.ini");
        prepare_download(root.path(), model, variant, first).unwrap();
        assert_eq!(
            fs::read_dir(first_ini.parent().unwrap()).unwrap().count(),
            1
        );
        assert!(!next_ini.exists());
        assert!(default_tier(root.path(), model, variant).unwrap().is_none());
        remember_download(root.path(), model, variant, first).unwrap();
        let edited = "; hand edit\nctx-size=4096\ngpu-layers=8\n";
        fs::write(&first_ini, edited).unwrap();
        let params = launch_params(root.path(), model, variant, Some(next))
            .unwrap()
            .unwrap();
        assert_eq!(params, next.params);
        let chosen = choose(root.path(), model, variant, None, false)
            .unwrap()
            .unwrap();
        assert_eq!(chosen.vram_gb, 12);
        assert_eq!(
            launch_params(root.path(), model, variant, Some(chosen))
                .unwrap()
                .unwrap()
                .ctx_size,
            4096
        );
        prepare_download(root.path(), model, variant, next).unwrap();
        remember_download(root.path(), model, variant, next).unwrap();
        assert_eq!(fs::read_to_string(first_ini).unwrap(), edited);
        assert_eq!(default_tier(root.path(), model, variant).unwrap(), Some(12));
        let rows = rows(root.path(), model, None, None);
        assert!(rows[0].is_default);
        assert_eq!(rows[0].context, 4096);
        assert!(!rows[1].is_default);
    }

    #[test]
    fn mismatched_variant_tier_pairs_fail_before_creating_settings() {
        let root = tempfile::tempdir().unwrap();
        let catalog = fixture_catalog();
        let model = catalog.model("fixture").unwrap();
        for (id, tier) in [("Q8", Some(12)), ("Q4", Some(24)), ("Q4", None)] {
            let variant = model.variant(id).unwrap();
            assert_eq!(
                choose(root.path(), model, variant, tier, true)
                    .unwrap_err()
                    .code,
                "selection"
            );
        }
        assert!(!root.path().join("models").exists());
    }

    #[test]
    fn old_ipc_callers_without_a_download_default_get_the_smallest_tier() {
        let root = tempfile::tempdir().unwrap();
        let catalog = fixture_catalog();
        let model = catalog.model("fixture").unwrap();
        let variant = model.variant("Q4").unwrap();
        assert_eq!(
            choose(root.path(), model, variant, None, false)
                .unwrap()
                .unwrap()
                .vram_gb,
            12
        );
    }

    #[test]
    fn publishing_a_file_cannot_clobber_an_existing_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(INI);
        fs::write(&path, "ctx-size=4096").unwrap();
        publish(&path, "ctx-size=2048").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "ctx-size=4096");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn no_preset_uses_optional_legacy_ini_without_creating_one() {
        let root = tempfile::tempdir().unwrap();
        let catalog = fixture_catalog();
        let model = catalog.model("fixture").unwrap();
        let variant = model.variant("Q8").unwrap();
        assert!(
            launch_params(root.path(), model, variant, None)
                .unwrap()
                .is_none()
        );
        assert!(!root.path().join("models").exists());
        let folder = root.path().join("models/fixture/.ez-presets/Q8");
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(INI);
        fs::write(&path, "ctx-size=3072").unwrap();
        assert_eq!(
            launch_params(root.path(), model, variant, None)
                .unwrap()
                .unwrap()
                .ctx_size,
            3072
        );
        for data in [
            vec![0xff],
            vec![b'#'; MAX_BYTES as usize + 1],
            b"api-key=DO_NOT_ECHO".to_vec(),
        ] {
            fs::write(&path, data).unwrap();
            let err = launch_params(root.path(), model, variant, None).unwrap_err();
            assert_eq!(err.code, "params_invalid");
            assert!(!err.detail.contains("DO_NOT_ECHO"));
        }
    }

    #[test]
    fn compares_nominal_gib_with_a_quarter_gib_reporting_margin() {
        let catalog = fixture_catalog();
        let preset = catalog.model("fixture").unwrap().vram_preset(16).unwrap();
        let gpu = |dedicated, memory, cuda, vulkan| Gpu {
            name: "fixture".into(),
            memory,
            local_available_bytes: None,
            dedicated_capacity_bytes: dedicated,
            shared_capacity_bytes: Some(64 * GIB),
            support: GpuSupport { cuda, vulkan },
        };
        let mut hw = Hardware {
            ram: Ram {
                total_bytes: 32 * GIB,
                available_bytes: 12 * GIB,
            },
            cpu: Default::default(),
            gpus: vec![gpu(16 * GIB - GIB / 4, GpuMemory::Dedicated, false, true)],
        };
        assert!(matches(preset, Some(&hw), Backend::Vulkan));
        assert!(!matches(preset, Some(&hw), Backend::Cuda));
        assert!(!matches(preset, Some(&hw), Backend::Cpu));
        assert!(!matches(preset, None, Backend::Vulkan));
        hw.ram.available_bytes -= 1;
        assert!(!matches(preset, Some(&hw), Backend::Vulkan));
        hw.ram.available_bytes += 1;
        hw.gpus[0].dedicated_capacity_bytes -= 1;
        assert!(!matches(preset, Some(&hw), Backend::Vulkan));
        hw.gpus = vec![
            gpu(8 * GIB, GpuMemory::Dedicated, true, true),
            gpu(16 * GIB, GpuMemory::Dedicated, false, true),
        ];
        assert!(!matches(preset, Some(&hw), Backend::Cuda));
        assert!(!matches(preset, Some(&hw), Backend::Vulkan));
        hw.gpus = vec![gpu(16 * GIB, GpuMemory::Unified, false, true)];
        assert!(!matches(preset, Some(&hw), Backend::Vulkan));
    }

    #[test]
    fn refuses_links_before_creating_children() {
        let root = tempfile::tempdir().unwrap();
        let catalog = fixture_catalog();
        let model = catalog.model("fixture").unwrap();
        let variant = model.variant("Q4").unwrap();
        let preset = model.vram_preset(12).unwrap();
        let dir = root.path().join("models/fixture");
        fs::create_dir_all(dir.join("outside")).unwrap();
        #[cfg(windows)]
        {
            use std::{os::windows::process::CommandExt, process::Command};
            assert!(
                Command::new("cmd.exe")
                    .current_dir(&dir)
                    .raw_arg("/D /C mklink /J .ez-presets outside")
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("outside"), dir.join(".ez-presets")).unwrap();
        let result = prepare_download(root.path(), model, variant, preset);
        #[cfg(windows)]
        fs::remove_dir(dir.join(".ez-presets")).unwrap();
        assert_eq!(result.unwrap_err().code, "params_invalid");
        assert_eq!(fs::read_dir(dir.join("outside")).unwrap().count(), 0);
    }

    #[test]
    fn maps_only_typed_ini_settings() {
        let params = parse("\u{feff}; 中文 comment\r\nctx-size=8192 # context\r\nfit-target=768\r\nspec-type=draft-mtp\r\nspec-draft-n-max=2\r\nimage-min-tokens=256\r\n", true, true, Some(16384)).unwrap();
        assert_eq!(
            params,
            LaunchParams {
                ctx_size: 8192,
                gpu_layers: None,
                fit_target_mib: Some(768),
                spec_draft_n_max: Some(2),
                image_min_tokens: Some(256)
            }
        );
        assert_eq!(
            parse(&render(&params, true), true, true, None).unwrap(),
            params
        );
        assert!(render(&params, true).contains("spec-type = draft-mtp"));
        assert_eq!(
            parse("ctx-size=8192\ngpu-layers=12", false, false, None)
                .unwrap()
                .gpu_layers,
            Some(12)
        );
    }

    #[test]
    fn rejects_overrides_sections_duplicates_and_invalid_values() {
        for line in [
            "model=other.gguf",
            "mmproj=other.gguf",
            "host=0.0.0.0",
            "api-key=hidden",
            "port=8080",
            "include=other.ini",
            "[section]",
            "ctx-size=2048",
            "gpu-layers=+4",
            "gpu-layers=auto --port 80",
            "spec-type=none",
            "spec-draft-n-max=0",
            "fit-target=999\ngpu-layers=4",
        ] {
            assert!(
                parse(&format!("ctx-size=4096\n{line}"), true, true, None).is_err(),
                "{line}"
            );
        }
        assert!(parse("ctx-size=0", false, false, None).is_err());
        assert!(parse("ctx-size=4096", false, false, Some(2048)).is_err());
        for line in [
            "spec-type=draft-mtp",
            "spec-draft-n-max=2",
            "image-min-tokens=256",
        ] {
            assert!(parse(&format!("ctx-size=4096\n{line}"), false, false, None).is_err());
        }
        assert!(parse("ctx-size=4096", true, false, None).is_ok());
    }
}
