//! Android only: extracts the bundled APK assets (`assets/d2r/**`: `data/*`, `models/ppocr/*`) into the
//! app-private `filesDir/d2r` so the desktop file-based loaders (DataBundle, PP-OCRv5, SQLite) work unchanged.
//!
//! `assets/d2r/manifest.txt` (written by `tools/android_prepare.ps1`) lists `relative/path<TAB>size` lines.
//! Extraction runs on first launch and whenever the bundled manifest differs from the installed copy
//! (i.e. after an app update). The manifest is written last, so an interrupted extraction is retried.

use jni::JNIEnv;
use jni::objects::{JObject, JString, JValue};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

const ASSET_ROOT: &str = "d2r";
const MANIFEST: &str = "manifest.txt";

pub struct AndroidDirs {
    /// `filesDir/d2r`: extracted `data/` and `models/ppocr/` (used as `app_root`).
    pub app_root: PathBuf,
    /// `filesDir/userdata`: SQLite DB, logs, backups, CSV exports.
    pub user_data: PathBuf,
}

/// tao initializes the ndk context before it starts the Rust main, so it is available here; no polling
/// (and no process-wide panic-hook swap) is needed.
fn android_context() -> Result<ndk_context::AndroidContext, String> {
    std::panic::catch_unwind(ndk_context::android_context)
        .map_err(|_| "Android 컨텍스트를 가져오지 못했습니다.".to_string())
}

fn jerr(env: &mut JNIEnv, what: &str, e: jni::errors::Error) -> String {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    format!("{what}: {e}")
}

fn read_asset_to(env: &mut JNIEnv, assets: &JObject, name: &str, mut out: impl Write) -> Result<u64, String> {
    let jname = env.new_string(name).map_err(|e| jerr(env, name, e))?;
    let stream = env
        .call_method(assets, "open", "(Ljava/lang/String;)Ljava/io/InputStream;", &[JValue::Object(&jname)])
        .and_then(|v| v.l())
        .map_err(|e| jerr(env, &format!("asset open {name}"), e))?;
    let jbuf = env.new_byte_array(64 * 1024).map_err(|e| jerr(env, name, e))?;
    let mut buf = vec![0i8; 64 * 1024];
    let mut total = 0u64;
    let result = loop {
        let n = match env.call_method(&stream, "read", "([B)I", &[JValue::Object(&jbuf)]).and_then(|v| v.i()) {
            Ok(n) => n,
            Err(e) => break Err(jerr(env, &format!("asset read {name}"), e)),
        };
        if n < 0 {
            break Ok(total);
        }
        let n = n as usize;
        if let Err(e) = env.get_byte_array_region(&jbuf, 0, &mut buf[..n]) {
            break Err(jerr(env, name, e));
        }
        // SAFETY: i8 and u8 have identical size/alignment.
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), n) };
        if let Err(e) = out.write_all(bytes) {
            break Err(format!("write {name}: {e}"));
        }
        total += n as u64;
    };
    let _ = env.call_method(&stream, "close", "()V", &[]);
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    result
}

fn safe_rel(rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    p.components().all(|c| matches!(c, Component::Normal(_))).then(|| p.to_path_buf())
}

fn extract(env: &mut JNIEnv, assets: &JObject, app_root: &Path) -> Result<(), String> {
    let mut manifest = Vec::new();
    read_asset_to(env, assets, &format!("{ASSET_ROOT}/{MANIFEST}"), &mut manifest)?;
    let installed_manifest = app_root.join(MANIFEST);
    if std::fs::read(&installed_manifest).ok().as_deref() == Some(manifest.as_slice()) {
        return Ok(());
    }
    let text = String::from_utf8(manifest.clone()).map_err(|e| format!("manifest utf8: {e}"))?;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (rel, size) = line.split_once('\t').ok_or_else(|| format!("manifest 형식 오류: {line}"))?;
        let rel_path = safe_rel(rel).ok_or_else(|| format!("manifest 경로 오류: {rel}"))?;
        let expected: u64 = size.trim().parse().map_err(|_| format!("manifest 크기 오류: {line}"))?;
        let dst = app_root.join(&rel_path);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
        }
        let tmp = dst.with_extension("part");
        let file = std::fs::File::create(&tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
        let mut writer = std::io::BufWriter::new(file);
        let written = read_asset_to(env, assets, &format!("{ASSET_ROOT}/{rel}"), &mut writer)?;
        writer.flush().map_err(|e| format!("flush {}: {e}", tmp.display()))?;
        drop(writer);
        if written != expected {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("{rel}: 크기 불일치 ({written} != {expected})"));
        }
        std::fs::rename(&tmp, &dst).map_err(|e| format!("rename {}: {e}", dst.display()))?;
    }
    std::fs::write(&installed_manifest, &manifest).map_err(|e| format!("manifest 저장 실패: {e}"))?;
    Ok(())
}

/// Resolves the app-private directories and makes sure the bundled assets are extracted.
pub fn prepare() -> Result<AndroidDirs, String> {
    let ctx = android_context()?;
    // SAFETY: pointers come from tao's `ndk_context::initialize_android_context` and stay valid for the process.
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }.map_err(|e| format!("JavaVM: {e}"))?;
    let mut env = vm.attach_current_thread().map_err(|e| format!("JNI attach: {e}"))?;
    let context = unsafe { JObject::from_raw(ctx.context().cast()) };

    let files_dir = env
        .call_method(&context, "getFilesDir", "()Ljava/io/File;", &[])
        .and_then(|v| v.l())
        .and_then(|f| env.call_method(&f, "getAbsolutePath", "()Ljava/lang/String;", &[]))
        .and_then(|v| v.l())
        .map_err(|e| jerr(&mut env, "getFilesDir", e))?;
    let files_dir: String = env
        .get_string(&JString::from(files_dir))
        .map_err(|e| jerr(&mut env, "getFilesDir", e))?
        .into();
    let files_dir = PathBuf::from(files_dir);

    let assets = env
        .call_method(&context, "getAssets", "()Landroid/content/res/AssetManager;", &[])
        .and_then(|v| v.l())
        .map_err(|e| jerr(&mut env, "getAssets", e))?;

    let app_root = files_dir.join(ASSET_ROOT);
    std::fs::create_dir_all(&app_root).map_err(|e| format!("mkdir {}: {e}", app_root.display()))?;
    extract(&mut env, &assets, &app_root)?;
    Ok(AndroidDirs { app_root, user_data: files_dir.join("userdata") })
}
