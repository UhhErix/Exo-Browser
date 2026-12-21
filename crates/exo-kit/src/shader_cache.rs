//! The DX12 shaders Rune compiles from WGSL while the app runs (the glass's optics and diffusion,
//! and any Rune shader its precompiled archives miss), kept on disk between launches.
//!
//! FXC takes about 300 ms over the glass pipelines, on the UI thread inside the window's first GPU
//! frame, so every launch waited that long before the window showed. With [`install`] only the
//! first launch compiles them; later ones read the bytecode back.
//!
//! A file is named after the BLAKE3 of everything FXC is given (Rune's HLSL for the WGSL, entry
//! point, bindings and constants, and the profile), so a changed shader, pipeline layout or Rune
//! can never load old bytecode: it compiles and writes a new file. A file ends with the BLAKE3 of
//! its bytecode, and one that doesn't match is compiled again. Writes go to a temporary file that
//! is renamed into place; the folder keeps the newest [`KEEP`] files. Bytecode from an older
//! `d3dcompiler_47.dll` stays valid DXBC, so the compiler's version is not part of the name.

use std::path::PathBuf;

/// How many compiled shaders the folder keeps; the oldest go when a compile adds one past it.
pub const KEEP: usize = 64;

/// Compiles Rune's runtime DX12 shaders through a cache in `dir` from now on. Call it first in
/// `main`, before Rune makes a GPU: the first compiler registered wins, so a later call returns
/// `false` and changes nothing. Off Windows it does nothing and returns `false`.
pub fn install(dir: PathBuf) -> bool {
    #[cfg(target_os = "windows")]
    {
        dx12::install(dir)
    }
    #[cfg(not(target_os = "windows"))]
    {
        drop(dir);
        false
    }
}

#[cfg(target_os = "windows")]
mod dx12 {
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    use rune::wgpu::builtin_dxbc::archive_blake3_hex;
    use rune::wgpu::dx12::shader::{
        Dx12WgslCompilerHooks, RootSignatureBindings, ShaderError, ShaderStageKind,
        compile_hlsl_fxc, register_wgsl_compiler, validate_dxbc_container,
    };
    use rune::wgpu::wgsl_hooks::{self, HlslEmitRequest};

    use super::KEEP;

    /// Part of every name: a new layout of the files changes it.
    const FORMAT: &str = "exo shader cache 1";
    /// The hex BLAKE3 after the bytecode.
    const SEAL: usize = 64;

    static DIR: OnceLock<PathBuf> = OnceLock::new();

    pub(super) fn install(dir: PathBuf) -> bool {
        DIR.set(dir).is_ok() && register_wgsl_compiler(Dx12WgslCompilerHooks { compile })
    }

    fn compile(
        source: &str,
        entry_point: &str,
        stage: ShaderStageKind,
        bindings: &RootSignatureBindings,
        constants: &[(&str, f64)],
    ) -> Result<Vec<u8>, String> {
        compile_in(
            DIR.get().map(PathBuf::as_path),
            source,
            entry_point,
            stage,
            bindings,
            constants,
        )
    }

    /// Rune's own WGSL path (`compile_dx12_via_hooks` in rune-gpu), with the cache around FXC.
    pub(super) fn compile_in(
        dir: Option<&Path>,
        source: &str,
        entry_point: &str,
        stage: ShaderStageKind,
        bindings: &RootSignatureBindings,
        constants: &[(&str, f64)],
    ) -> Result<Vec<u8>, String> {
        let table = wgsl_hooks::get().ok_or_else(|| ShaderError::NoWgslCompiler.to_string())?;
        let hlsl = (table.emit_hlsl)(&HlslEmitRequest {
            source,
            entry_point: Some(entry_point),
            resource_map: &bindings.resource_map,
            sampler_index_buffers: &bindings.sampler_index_buffers,
            immediates_register: bindings
                .immediates
                .map(|(space, register, _)| (space, register)),
            special_constants_register: bindings.special_constants,
            constants,
        })?;
        let profile = match stage {
            ShaderStageKind::Vertex => "vs_5_1",
            ShaderStageKind::Fragment => "ps_5_1",
            ShaderStageKind::Compute => "cs_5_1",
        };
        let file = dir.map(|dir| dir.join(name(profile, entry_point, &hlsl.source)));
        if let Some(bytecode) = file.as_deref().and_then(read) {
            return Ok(bytecode);
        }
        let bytecode =
            compile_hlsl_fxc(&hlsl.source, entry_point, profile).map_err(|e| e.to_string())?;
        if let Some(file) = &file {
            write(file, &bytecode);
        }
        Ok(bytecode)
    }

    pub(super) fn name(profile: &str, entry_point: &str, hlsl: &str) -> String {
        let key = [FORMAT, profile, entry_point, hlsl].join("\0");
        format!("{}.dxbc", archive_blake3_hex(key.as_bytes()))
    }

    pub(super) fn read(file: &Path) -> Option<Vec<u8>> {
        let mut bytes = std::fs::read(file).ok()?;
        let end = bytes.len().checked_sub(SEAL)?;
        let sealed = bytes[end..] == *archive_blake3_hex(&bytes[..end]).as_bytes();
        (sealed && validate_dxbc_container(&bytes[..end]).is_ok()).then(|| {
            bytes.truncate(end);
            bytes
        })
    }

    pub(super) fn write(file: &Path, bytecode: &[u8]) {
        let Some(dir) = file.parent() else { return };
        let temp = file.with_extension(format!("{}.tmp", std::process::id()));
        let mut sealed = bytecode.to_vec();
        sealed.extend_from_slice(archive_blake3_hex(bytecode).as_bytes());
        let written = std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(&temp, &sealed))
            .and_then(|()| std::fs::rename(&temp, file));
        if written.is_err() {
            let _ = std::fs::remove_file(&temp);
            return;
        }
        prune(dir);
    }

    fn prune(dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut files: Vec<_> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "dxbc"))
            .filter_map(|path| Some((std::fs::metadata(&path).ok()?.modified().ok()?, path)))
            .collect();
        if files.len() <= KEEP {
            return;
        }
        files.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
        for (_, path) in files.drain(KEEP..) {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::KEEP;
    use super::dx12::{compile_in, name, read, write};
    use rune::wgpu::dx12::shader::{RootSignatureBindings, ShaderStageKind};

    const WGSL: &str =
        "@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i & 1u), f32(i >> 1u), 0.0, 1.0);
}
@fragment fn fragment() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.5, 0.25, 1.0);
}
";

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("exo-shader-cache-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn dxbc(len: usize) -> Vec<u8> {
        let mut bytes = vec![7u8; len.max(32)];
        bytes[..4].copy_from_slice(b"DXBC");
        bytes
    }

    #[test]
    fn every_input_fxc_sees_names_its_own_file() {
        let base = name(
            "ps_5_1",
            "fragment",
            "float4 main() : SV_Target { return 1; }",
        );
        assert_eq!(
            base,
            name(
                "ps_5_1",
                "fragment",
                "float4 main() : SV_Target { return 1; }"
            )
        );
        assert_ne!(
            base,
            name(
                "vs_5_1",
                "fragment",
                "float4 main() : SV_Target { return 1; }"
            )
        );
        assert_ne!(
            base,
            name(
                "ps_5_1",
                "vertex",
                "float4 main() : SV_Target { return 1; }"
            )
        );
        assert_ne!(
            base,
            name(
                "ps_5_1",
                "fragment",
                "float4 main() : SV_Target { return 0; }"
            )
        );
        assert!(base.ends_with(".dxbc") && base.len() == 64 + ".dxbc".len());
    }

    #[test]
    fn only_a_sealed_whole_container_reads_back() {
        let dir = scratch("seal");
        let file = dir.join("a.dxbc");
        let bytecode = dxbc(96);
        write(&file, &bytecode);
        assert_eq!(read(&file).as_deref(), Some(&bytecode[..]));

        let mut flipped = std::fs::read(&file).unwrap();
        flipped[40] ^= 1;
        std::fs::write(&file, &flipped).unwrap();
        assert_eq!(read(&file), None, "a changed byte fails the seal");

        let whole = {
            write(&file, &bytecode);
            std::fs::read(&file).unwrap()
        };
        std::fs::write(&file, &whole[..whole.len() - 1]).unwrap();
        assert_eq!(read(&file), None, "a cut-off file fails the seal");

        let mut not_dxbc = b"NOPE".to_vec();
        not_dxbc.extend_from_slice(&[0; 60]);
        write(&file, &not_dxbc);
        assert_eq!(
            read(&file),
            None,
            "sealed bytes that aren't DXBC don't load"
        );
        assert_eq!(read(&dir.join("missing.dxbc")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_folder_keeps_the_newest_files() {
        let dir = scratch("prune");
        for i in 0..KEEP + 3 {
            write(&dir.join(format!("{i:03}.dxbc")), &dxbc(32 + i));
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left.len(), KEEP);
        assert_eq!(left[0], "003.dxbc", "the three oldest went");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_compile_reads_what_the_first_wrote() {
        rune::wgpu::register_wgsl_compiler();
        let dir = scratch("compile");
        let bindings = RootSignatureBindings::default();
        let first = compile_in(
            Some(&dir),
            WGSL,
            "fragment",
            ShaderStageKind::Fragment,
            &bindings,
            &[],
        )
        .expect("FXC compiles the test shader");
        assert_eq!(&first[..4], b"DXBC");
        let files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        assert_eq!(files.len(), 1, "one file per compiled stage");

        // Replace the bytecode with a marked copy: a read, not a compile, returns it.
        let mut marked = first.clone();
        *marked.last_mut().unwrap() ^= 0xff;
        write(&files[0], &marked);
        let second = compile_in(
            Some(&dir),
            WGSL,
            "fragment",
            ShaderStageKind::Fragment,
            &bindings,
            &[],
        )
        .unwrap();
        assert_eq!(second, marked);

        let vertex = compile_in(
            Some(&dir),
            WGSL,
            "vertex",
            ShaderStageKind::Vertex,
            &bindings,
            &[],
        )
        .unwrap();
        assert_ne!(vertex, first);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
