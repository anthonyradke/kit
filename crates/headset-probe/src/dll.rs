//! `headset-probe kit-dll <kit_apo.dll>` checks the DLL through its class
//! factory and COM interfaces. Give it a directory to run the full measurement
//! program alongside the Sonar takes. Both modes use a private registry key
//! so a measurement cannot replace the listener's curve or turn off their EQ.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use windows::core::{implement, Interface, Ref, GUID, HRESULT, PCSTR};
use windows::Win32::Media::Audio::Apo::*;
use windows::Win32::Media::Audio::WAVEFORMATEX;
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::IClassFactory;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{RegOverridePredefKey, HKEY, HKEY_LOCAL_MACHINE};
use windows_core::BOOL;
use winreg::enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS, REG_CREATED_NEW_KEY, REG_OPTION_VOLATILE};
use winreg::RegKey;

use crate::measure;
use crate::signals::{Program, RATE};

/// The engine's period at 48 kHz.
const PERIOD: usize = 480;

#[implement(IAudioMediaType)]
struct Format(UNCOMPRESSEDAUDIOFORMAT);

impl IAudioMediaType_Impl for Format_Impl {
    fn IsCompressedFormat(&self) -> windows::core::Result<BOOL> {
        Ok(false.into())
    }
    fn IsEqual(&self, _other: Ref<'_, IAudioMediaType>) -> windows::core::Result<u32> {
        Ok(0)
    }
    fn GetAudioFormat(&self) -> *mut WAVEFORMATEX {
        std::ptr::null_mut()
    }
    fn GetUncompressedAudioFormat(&self, out: *mut UNCOMPRESSEDAUDIOFORMAT) -> windows::core::Result<()> {
        unsafe { *out = self.0 };
        Ok(())
    }
}

type GetClassObject = unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut std::ffi::c_void) -> HRESULT;

/// This single-purpose command runs in its own process. The DLL's settings
/// thread lives until exit, so keep the process-local override in place even
/// after removing the temporary keys. Never point it back at live settings.
struct OfflineSettings {
    name: String,
    root: RegKey,
}

impl OfflineSettings {
    fn new(curve: &str) -> Result<Self> {
        let name = format!(r"Software\kit-probe-{:?}", GUID::new()?);
        let (root, disposition) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey_with_options_flags(&name, REG_OPTION_VOLATILE, KEY_ALL_ACCESS)?;
        if disposition != REG_CREATED_NEW_KEY {
            bail!("the temporary registry key already exists");
        }
        let settings = Self { name, root };
        let (key, _) = settings.root.create_subkey_with_options_flags(r"SOFTWARE\kit", REG_OPTION_VOLATILE, KEY_ALL_ACCESS)?;
        key.set_value("HeadsetEq", &curve)?;
        key.set_value("HeadsetEqOn", &1u32)?;
        key.create_subkey_with_options_flags("Status", REG_OPTION_VOLATILE, KEY_ALL_ACCESS)?;
        unsafe { RegOverridePredefKey(HKEY_LOCAL_MACHINE, Some(HKEY(settings.root.raw_handle()))) }.ok()?;
        Ok(settings)
    }

    fn wait_for_curve(&self) -> Result<()> {
        // The watcher publishes its first status after reading the curve.
        let status = self.root.open_subkey(kit_apo::health::KEY)?;
        let start = Instant::now();
        while status.get_raw_value(kit_apo::health::VALUE).is_err() {
            if start.elapsed() >= Duration::from_secs(5) {
                bail!("the EQ did not read its private settings");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

impl Drop for OfflineSettings {
    fn drop(&mut self) {
        if let Err(e) = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&self.name) {
            eprintln!("could not remove the temporary registry key: {e}");
        }
    }
}

fn process(dll: &Path, curve: &str, prog: &[[f32; 2]]) -> Result<Vec<[f32; 2]>> {
    kit_eq::Curve::parse(curve).map_err(anyhow::Error::msg)?;
    sysaudio::com_init();
    let settings = OfflineSettings::new(curve).context("isolate the offline EQ settings")?;
    let wide: Vec<u16> = dll.as_os_str().to_string_lossy().encode_utf16().chain(Some(0)).collect();
    unsafe {
        let module = LoadLibraryW(windows::core::PCWSTR(wide.as_ptr())).with_context(|| format!("load {}", dll.display()))?;
        let entry = GetProcAddress(module, PCSTR(c"DllGetClassObject".as_ptr() as *const u8)).context("no DllGetClassObject")?;
        let get: GetClassObject = std::mem::transmute(entry);
        let mut factory = std::ptr::null_mut();
        get(&kit_apo::eq::CLSID, &IClassFactory::IID, &mut factory).ok().context("the DLL has no headset EQ class")?;
        let factory = IClassFactory::from_raw(factory);
        let apo: IAudioProcessingObject = factory.CreateInstance(None)?;
        settings.wait_for_curve()?;
        let ty: IAudioMediaType = Format(UNCOMPRESSEDAUDIOFORMAT {
            guidFormatType: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
            dwSamplesPerFrame: 2,
            dwBytesPerSampleContainer: 4,
            dwValidBitsPerSample: 32,
            fFramesPerSecond: RATE as f32,
            dwChannelMask: 3,
        })
        .into();
        apo.IsInputFormatSupported(None, &ty).context("the EQ refuses 48 kHz stereo float")?;
        let desc = APO_CONNECTION_DESCRIPTOR {
            Type: APO_CONNECTION_BUFFER_TYPE_ALLOCATED,
            pBuffer: 0,
            u32MaxFrameCount: PERIOD as u32,
            pFormat: std::mem::ManuallyDrop::new(Some(ty.clone())),
            u32Signature: 0,
        };
        let d: *const APO_CONNECTION_DESCRIPTOR = &desc;
        let config: IAudioProcessingObjectConfiguration = apo.cast()?;
        config.LockForProcess(&[d], &[d])?;
        let latency = apo.GetLatency()?;
        eprintln!("  locked; latency {:.2} ms", latency as f64 / 10_000.0);
        let rt: IAudioProcessingObjectRT = apo.cast()?;
        let mut out = Vec::with_capacity(prog.len());
        let mut ran = false;
        for chunk in prog.chunks(PERIOD) {
            let mut buf: Vec<f32> = chunk.iter().flatten().copied().collect();
            let silent = buf.iter().all(|&x| x == 0.0);
            let inp = APO_CONNECTION_PROPERTY {
                pBuffer: buf.as_mut_ptr() as usize,
                u32ValidFrameCount: chunk.len() as u32,
                u32BufferFlags: if silent { BUFFER_SILENT } else { BUFFER_VALID },
                u32Signature: 0,
            };
            let mut o = inp;
            let ip: *const APO_CONNECTION_PROPERTY = &inp;
            let mut op: *mut APO_CONNECTION_PROPERTY = &mut o;
            rt.APOProcess(1, &ip, 1, &mut op);
            if o.u32ValidFrameCount as usize != chunk.len() {
                bail!("the EQ returned the wrong number of frames");
            }
            if o.u32BufferFlags == BUFFER_SILENT {
                buf.fill(0.0);
            }
            ran |= buf.as_chunks::<2>().0.iter().zip(chunk).any(|(a, b)| a[0] != b[0]);
            out.extend_from_slice(buf.as_chunks::<2>().0);
        }
        config.UnlockForProcess()?;
        if !ran {
            bail!("the EQ passed everything through unchanged; it never got the curve");
        }
        Ok(out)
    }
}

/// Check stereo processing, limiter delay, silence and a partial final period
/// against the same curve run directly through the reference processor.
pub fn check(dll: &Path) -> Result<()> {
    let curve = crate::model::sonar_main();
    let mut frames = vec![[0.0f32; 2]; 12 * PERIOD + 37];
    for (i, frame) in frames[..10 * PERIOD].iter_mut().enumerate() {
        let phase = std::f32::consts::TAU * i as f32 / RATE as f32;
        *frame = [(phase * 63.0).sin() * 0.95, (phase * 1000.0).sin() * 0.25];
    }
    let actual = process(dll, &curve.to_string(), &frames)?;
    let mut processor = kit_eq::Processor::new(&curve.design(RATE as f64), RATE as u32, 2, true);
    processor.process(frames.as_flattened_mut());
    for (i, (&got, &want)) in actual.as_flattened().iter().zip(frames.as_flattened()).enumerate() {
        if !got.is_finite() || (got - want).abs() > 1e-6 {
            bail!("EQ mismatch at sample {i}: expected {want}, got {got}");
        }
    }
    println!("kit EQ matched the reference processor for {} stereo frames", frames.len());
    Ok(())
}

/// `kit-dll`: process, save as `kit.wav` next to the Sonar takes, analyze.
pub fn run_cmd(dll: &Path, dir: &Path, curve: Option<&Path>) -> Result<()> {
    let text = match curve {
        Some(p) => std::fs::read_to_string(p).with_context(|| format!("read {}", p.display()))?,
        None => crate::model::sonar_main().to_string(),
    };
    std::fs::create_dir_all(dir)?;
    let prog = Program::standard();
    // Silence on both sides, like a recording: the analysis looks for the start.
    let mut frames = vec![[0.0f32; 2]; RATE / 4];
    frames.extend_from_slice(&prog.frames);
    frames.extend(std::iter::repeat_n([0.0f32; 2], RATE));
    eprintln!("kit: running {:.0} s through {} ...", frames.len() as f64 / RATE as f64, dll.display());
    let out = process(dll, &text, &frames)?;
    measure::write_wav(&dir.join("kit.wav"), &out)?;
    std::fs::write(dir.join("kit.txt"), format!("the measurement program\nkit's EQ APO ({}), offline\n", dll.display()))?;
    std::fs::write(dir.join("kit-curve.txt"), &text)?;
    crate::capture::analyze_dir(dir)
}
