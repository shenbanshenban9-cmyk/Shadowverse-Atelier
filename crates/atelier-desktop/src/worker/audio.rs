//! The worker owns both the player and its temporary WAV until playback stops.
use anyhow::{ensure, Context, Result};
use atelier_audio::{
    codec::{apply_wav_gain, ExternalTools, WavInfo},
    pck,
};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn executable(dir: Option<&Path>, name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", env::consts::EXE_SUFFIX);
    dir.map(Path::to_owned)
        .into_iter()
        .chain(
            env::var_os("PATH")
                .into_iter()
                .flat_map(|p| env::split_paths(&p).collect::<Vec<_>>()),
        )
        .map(|root| root.join(&file))
        .find(|p| p.is_file())
}

fn tools(dir: Option<&Path>, encode: bool) -> Result<ExternalTools> {
    let vgmstream = executable(dir, "vgmstream-cli")
        .or_else(|| executable(dir, "vgmstream"))
        .context(
            "未找到 vgmstream-cli，请将对应平台的解码工具放到 audio 目录或 PATH 后再试听或转换。",
        )?;
    let wav2wem = if encode {
        executable(dir, "wav2wem").context("缺少 wav2wem，请安装转换工具或直接选择 WEM 文件。")?
    } else {
        PathBuf::new()
    };
    Ok(ExternalTools { vgmstream, wav2wem })
}

pub fn convert(
    dir: Option<&Path>,
    path: &Path,
    template: impl FnOnce() -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "wem" => {
            let bytes = fs::read(path)?;
            pck::validate_wem(&bytes)?;
            Ok(bytes)
        }
        "wav" => Ok(tools(dir, true)?.convert_wav_to_wem(&fs::read(path)?, &template()?)?),
        "mp3" => {
            let tools = tools(dir, true)?;
            let wav = decode_mp3(dir, &tools, path)?;
            Ok(tools.convert_wav_to_wem(&wav, &template()?)?)
        }
        _ => anyhow::bail!("请选择 WEM、MP3 或 WAV 文件"),
    }
}

fn decode_mp3(dir: Option<&Path>, tools: &ExternalTools, path: &Path) -> Result<Vec<u8>> {
    let temp = tempfile::tempdir()?;
    let wav = temp.path().join("voice.wav");
    let mut command = if let Some(ffmpeg) = executable(dir, "ffmpeg") {
        let mut c = std::process::Command::new(ffmpeg);
        c.args(["-nostdin", "-v", "error", "-i"])
            .arg(path)
            .args(["-t", "121", "-acodec", "pcm_s16le"])
            .arg(&wav);
        c
    } else {
        let mut c = std::process::Command::new(&tools.vgmstream);
        c.arg("-o").arg(&wav).arg(path);
        c
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    ensure!(
        command.output()?.status.success(),
        "无法解码 MP3，请检查文件或在 audio 目录安装 ffmpeg"
    );
    Ok(fs::read(wav)?)
}
pub fn encode_wav_with_gain_to_wem(
    dir: Option<&Path>,
    wem: &[u8],
    gain: u16,
    template: &[u8],
) -> Result<Vec<u8>> {
    let tools = tools(dir, true)?;
    let wav = atelier_core::cards::preview_wem_gain(&tools, wem, f32::from(gain) / 100.)?;
    Ok(tools.convert_wav_to_wem(&wav, template)?)
}
pub fn peaks(dir: Option<&Path>, wem: &[u8]) -> Result<Vec<f32>> {
    Ok(waveform(&tools(dir, false)?.decode_wem_to_wav(wem)?)?.0)
}

fn waveform(wav: &[u8]) -> Result<(Vec<f32>, f64)> {
    let info = WavInfo::parse(wav)?;
    let mut chunks = &wav[12..];
    while chunks.len() >= 8 {
        let len = u32::from_le_bytes(chunks[4..8].try_into()?) as usize;
        if &chunks[..4] == b"data" {
            let mut bars = vec![0f32; 96];
            for (i, sample) in chunks[8..8 + len].as_chunks::<2>().0.iter().enumerate() {
                let peak =
                    i16::from_le_bytes([sample[0], sample[1]]).unsigned_abs() as f32 / 32768.;
                let index = i * bars.len() / (len / 2);
                bars[index] = bars[index].max(peak);
            }
            return Ok((bars, info.duration_secs));
        }
        chunks = &chunks[8 + len + len % 2..];
    }
    anyhow::bail!("未找到 WAV 采样数据")
}

#[derive(Default)]
pub struct Player {
    source: Option<(std::time::Instant, Vec<u8>)>,
    file: Option<tempfile::NamedTempFile>,
    #[cfg(not(windows))]
    child: Option<std::process::Child>,
}
impl Player {
    pub fn preview(
        &mut self,
        dir: Option<&Path>,
        wem: &[u8],
        gain: u16,
    ) -> Result<(Vec<f32>, f64)> {
        let wav = tools(dir, false)?.decode_wem_to_wav(wem)?;
        let peaks = waveform(&wav)?;
        self.start(apply_wav_gain(&wav, f32::from(gain) / 100.)?)?;
        self.source = Some((std::time::Instant::now(), wav));
        Ok(peaks)
    }
    pub fn set_gain(&mut self, gain: u16) -> Result<()> {
        let Some((start, raw)) = &self.source else {
            return Ok(());
        };
        let info = WavInfo::parse(raw)?;
        let mut wav = apply_wav_gain(raw, f32::from(gain) / 100.)?;
        // apply_wav_gain normalizes the RIFF header to 44 bytes. Resume on a
        // complete interleaved sample frame, always from the unscaled source.
        let frames = (start.elapsed().as_secs_f64() * f64::from(info.sample_rate)) as usize;
        if frames >= info.num_frames as usize {
            return Ok(());
        }
        wav.drain(44..44 + frames * usize::from(info.channels) * 2);
        let n = wav.len() as u32;
        wav[4..8].copy_from_slice(&(n - 8).to_le_bytes());
        wav[40..44].copy_from_slice(&(n - 44).to_le_bytes());
        self.stop_output();
        self.start(wav)
    }
    fn start(&mut self, wav: Vec<u8>) -> Result<()> {
        let file = tempfile::Builder::new().suffix(".wav").tempfile()?;
        fs::write(file.path(), wav)?;
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Media::Audio::*;
            let name: Vec<_> = file.path().as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: PlaySoundW takes a NUL-terminated filename and no module handle.
            let ok = unsafe {
                PlaySoundW(
                    name.as_ptr(),
                    std::ptr::null_mut(),
                    SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
                )
            };
            ensure!(ok != 0, "无法播放 WAV，请检查音频输出设备");
        }
        #[cfg(not(windows))]
        {
            let program = if cfg!(target_os = "macos") {
                "/usr/bin/afplay"
            } else {
                "aplay"
            };
            let mut child = std::process::Command::new(program)
                .arg(file.path())
                .spawn()
                .context("无法启动本地音频播放器")?;
            ensure!(
                child.try_wait()?.is_none(),
                "无法播放 WAV，请检查音频输出设备"
            );
            self.child = Some(child);
        }
        self.file = Some(file);
        Ok(())
    }
    pub fn stop(&mut self) {
        self.source = None;
        self.stop_output();
    }
    fn stop_output(&mut self) {
        #[cfg(windows)]
        if self.file.is_some() {
            // SAFETY: NULL is the documented stop request for PlaySoundW.
            unsafe {
                windows_sys::Win32::Media::Audio::PlaySoundW(
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    0,
                );
            }
        }
        #[cfg(not(windows))]
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.file = None;
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

#[test]
fn waveform_reads_pcm_chunks_and_peaks() {
    let mut wav = b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x04\0\0\0\0\x80\0\x40".to_vec();
    let (bars, _) = waveform(&wav).unwrap();
    assert_eq!((bars[0], bars[48]), (1., 0.5));
    wav.pop();
    assert!(waveform(&wav).is_err());
}
