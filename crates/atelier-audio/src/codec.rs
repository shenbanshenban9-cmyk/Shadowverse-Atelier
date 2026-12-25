//! PCM WAV 输入检查与外部 Wwise Vorbis 编解码工具。
use crate::{pck::validate_wem, u32_at, Error, Result};
use std::{
    ffi::OsString,
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WavInfo {
    pub channels: u16,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub num_frames: u32,
    pub duration_secs: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WemTemplateInfo {
    pub codec: u16,
    pub channels: u16,
    pub sample_rate: u32,
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*bytes.get(offset..)?.first_chunk()?))
}

fn format_header(fmt: &[u8]) -> Option<(u16, u16, u32)> {
    Some((u16_at(fmt, 0)?, u16_at(fmt, 2)?, u32_at(fmt, 4)?))
}

impl WavInfo {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        Self::parse_data(bytes).map(|(info, _)| info)
    }

    fn parse_data(bytes: &[u8]) -> Result<(Self, &[u8])> {
        validate_wem(bytes).map_err(|_| Error::Wav("RIFF/WAVE 文件头或长度错误"))?;
        let mut rest = &bytes[12..];
        let mut format = None;
        while !rest.is_empty() {
            let size = u32_at(rest, 4).ok_or(Error::Wav("区块头不完整"))? as usize;
            let (chunk, tail) = rest[8..]
                .split_at_checked(size)
                .ok_or(Error::Wav("区块长度越界"))?;
            match &rest[..4] {
                b"fmt " => format = Some(chunk),
                b"data" => {
                    let fmt = format.ok_or(Error::Wav("data 前缺少 fmt"))?;
                    return Ok((Self::from_pcm(fmt, size as u32)?, chunk));
                }
                _ => {}
            }
            rest = tail.get(size % 2..).ok_or(Error::Wav("缺少区块对齐字节"))?;
        }
        Err(Error::Wav("缺少 data"))
    }

    fn from_pcm(fmt: &[u8], size: u32) -> Result<Self> {
        let (codec, channels, sample_rate) = format_header(fmt).ok_or(Error::Wav("fmt 不完整"))?;
        let bits_per_sample = u16_at(fmt, 14).ok_or(Error::Wav("缺少位深"))?;
        // Python wave 也接受 WAVE_FORMAT_EXTENSIBLE 的 PCM 子格式。
        const PCM_GUID: [u8; 16] = [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
        let pcm = codec == 1 || (codec == 0xfffe && fmt.get(24..40) == Some(&PCM_GUID));
        if !pcm || !matches!(channels, 1 | 2) || bits_per_sample != 16 {
            return Err(Error::Wav("音频必须为单声道或双声道的 16 位 PCM"));
        }
        let frame_size = u32::from(channels) * 2;
        if !size.is_multiple_of(frame_size) || sample_rate == 0 {
            return Err(Error::Wav("采样帧不完整或采样率为零"));
        }
        let num_frames = size / frame_size;
        let duration_secs = f64::from(num_frames) / f64::from(sample_rate);
        if duration_secs <= 0.0 || duration_secs > 120.0 {
            return Err(Error::Wav("语音长度须在 0 到 120 秒之间"));
        }
        Ok(Self {
            channels,
            sample_rate,
            bits_per_sample,
            num_frames,
            duration_secs,
        })
    }
}

/// Apply a linear gain to interleaved PCM16 samples. Rebuild the RIFF header so
/// optional chunks (including stale peak data) never become part of the signal.
pub fn apply_wav_gain(wav_bytes: &[u8], gain: f32) -> Result<Vec<u8>> {
    let (info, samples) = WavInfo::parse_data(wav_bytes)?;
    if !gain.is_finite() {
        return Err(Error::Wav("无效的音量增益"));
    }
    let gain = gain.clamp(0., 2.);
    let align = info.channels * 2;
    let rate = info
        .sample_rate
        .checked_mul(align.into())
        .ok_or(Error::Wav("采样率过大"))?;
    let size = samples.len() as u32;
    let mut wav = Vec::with_capacity(44 + samples.len());
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0");
    wav.extend(info.channels.to_le_bytes());
    wav.extend(info.sample_rate.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend(align.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    for &pair in samples.as_chunks::<2>().0 {
        // Math.round ties towards +infinity. Rust float-to-int casts saturate.
        let value = i16::from_le_bytes(pair) as f32 * gain;
        wav.extend(((value + 0.5).floor() as i16).to_le_bytes());
    }
    Ok(wav)
}

impl WemTemplateInfo {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let pos = bytes
            .windows(4)
            .position(|tag| tag == b"fmt ")
            .ok_or(Error::Wem)?;
        let size = u32_at(bytes, pos + 4).ok_or(Error::Wem)? as usize;
        let fmt = bytes[pos + 8..].get(..size).ok_or(Error::Wem)?;
        let (codec, channels, sample_rate) = format_header(fmt).ok_or(Error::Wem)?;
        if codec != 0xffff {
            return Err(Error::UnsupportedCodec);
        }
        if channels == 0 || sample_rate == 0 {
            return Err(Error::Wem);
        }
        Ok(Self {
            codec,
            channels,
            sample_rate,
        })
    }
}

pub fn build_encode_args(
    source: &Path,
    target: &Path,
    input: &WavInfo,
    template: &WemTemplateInfo,
) -> Vec<OsString> {
    let mut args = vec![
        source.into(),
        "-o".into(),
        target.into(),
        "-q".into(),
        "4".into(),
    ];
    if input.sample_rate != template.sample_rate {
        args.extend(["-resample".into(), template.sample_rate.to_string().into()]);
    }
    if template.channels == 1 && input.channels == 2 {
        args.push("-downmix".into());
    }
    args
}

pub struct ExternalTools {
    pub wav2wem: PathBuf,
    pub vgmstream: PathBuf,
}

// stderr 写到临时文件，避免等待进程时被填满的管道阻塞。
fn run_tool(tool: &Path, args: &[OsString], output: &Path, timeout: Duration) -> Result<()> {
    let mut log = tempfile::tempfile()?;
    let mut command = Command::new(tool);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log.try_clone()?)
        .spawn()?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            child.wait()?;
            return Err(Error::Timeout(tool.into()));
        }
        thread::sleep(Duration::from_millis(10));
    };
    if !status.success() || !output.is_file() {
        log.seek(SeekFrom::Start(log.metadata()?.len().saturating_sub(2000)))?;
        let mut bytes = Vec::new();
        log.read_to_end(&mut bytes)?;
        let message = String::from_utf8_lossy(&bytes);
        let detail = if !status.success() {
            status.to_string()
        } else {
            "未生成输出文件".into()
        };
        let tail = message
            .chars()
            .skip(message.chars().count().saturating_sub(500))
            .collect::<String>();
        return Err(Error::Tool {
            tool: tool.into(),
            detail: format!("{detail} {tail}"),
        });
    }
    Ok(())
}

impl ExternalTools {
    fn decode(&self, source: &Path, target: &Path) -> Result<()> {
        let args = ["-o".into(), target.into(), source.into()];
        run_tool(&self.vgmstream, &args, target, Duration::from_secs(30))
    }

    pub fn convert_wav_to_wem(&self, wav_bytes: &[u8], template_wem: &[u8]) -> Result<Vec<u8>> {
        let input = WavInfo::parse(wav_bytes)?;
        let template = WemTemplateInfo::parse(template_wem)?;
        let folder = tempfile::Builder::new().prefix("craft-wem-").tempdir()?;
        let source = folder.path().join("source.wav");
        let target = folder.path().join("output.wem");
        fs::write(&source, wav_bytes)?;
        let args = build_encode_args(&source, &target, &input, &template);
        run_tool(&self.wav2wem, &args, &target, Duration::from_secs(90))?;
        self.decode(&target, &folder.path().join("check.wav"))?;
        let wem = fs::read(target)?;
        validate_wem(&wem)?;
        Ok(wem)
    }

    pub fn decode_acb(&self, source: &Path) -> Result<Vec<u8>> {
        let folder = tempfile::tempdir()?;
        let out = folder.path().join("out.wav");
        self.decode(source, &out)?;
        Ok(fs::read(out)?)
    }
    pub fn decode_wem_to_wav(&self, wem_bytes: &[u8]) -> Result<Vec<u8>> {
        validate_wem(wem_bytes)?;
        let folder = tempfile::tempdir()?;
        let source = folder.path().join("source.wem");
        let target = folder.path().join("output.wav");
        fs::write(&source, wem_bytes)?;
        self.decode(&source, &target)?;
        Ok(fs::read(target)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(channels: u16, bits: u16, frames: u32) -> Vec<u8> {
        let width = channels * (bits / 8);
        let size = frames * u32::from(width);
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + size).to_le_bytes());
        bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0");
        bytes.extend(channels.to_le_bytes());
        bytes.extend(8000u32.to_le_bytes());
        bytes.extend((8000 * u32::from(width)).to_le_bytes());
        bytes.extend(width.to_le_bytes());
        bytes.extend(bits.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend(size.to_le_bytes());
        bytes.resize(44 + size as usize, 0);
        bytes
    }

    const TEMPLATE: &[u8] = b"fmt \x08\0\0\0\xff\xff\x01\0\x80\xbb\0\0";

    #[test]
    fn pcm_limits_and_truncation() {
        let stereo = wav(2, 16, 4000);
        assert_eq!(
            WavInfo::parse(&stereo).unwrap(),
            WavInfo {
                channels: 2,
                sample_rate: 8000,
                bits_per_sample: 16,
                num_frames: 4000,
                duration_secs: 0.5,
            }
        );
        assert_eq!(
            WavInfo::parse(&wav(1, 16, 960000)).unwrap().duration_secs,
            120.0
        );
        for bad in [
            wav(1, 16, 960001),
            wav(1, 16, 0),
            wav(1, 8, 4),
            wav(3, 16, 4),
            wav(1, 24, 4),
        ] {
            assert!(WavInfo::parse(&bad).is_err());
        }
        for pos in 0..44 {
            assert!(WavInfo::parse(&stereo[..pos]).is_err());
        }
        let mut malformed = stereo;
        malformed[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(WavInfo::parse(&malformed).is_err());
    }

    #[test]
    fn gain_stereo_clips_and_preserves_interleaving() {
        let mut input = wav(2, 16, 2);
        input.truncate(44);
        input.extend(
            [3i16, -3, 20000, -20000]
                .into_iter()
                .flat_map(i16::to_le_bytes),
        );
        assert_eq!(apply_wav_gain(&input, 1.).unwrap(), input);
        for (gain, expected) in [
            (0., [0; 4]),
            (-1., [0; 4]),
            (1.5, [5, -4, 30000, -30000]),
            (2., [6, -6, i16::MAX, i16::MIN]),
            (3., [6, -6, i16::MAX, i16::MIN]),
        ] {
            let result = apply_wav_gain(&input, gain).unwrap();
            assert_eq!(&result[..44], &input[..44]);
            assert_eq!(
                result[44..],
                expected
                    .into_iter()
                    .flat_map(i16::to_le_bytes)
                    .collect::<Vec<_>>()
            );
        }
        assert!(apply_wav_gain(&input, f32::NAN).is_err());
        assert!(apply_wav_gain(&wav(1, 8, 4), 1.).is_err());
        assert!(apply_wav_gain(b"not RIFF", 1.).is_err());
    }

    #[test]
    fn wav_chunks_and_pcm_format() {
        let mut bytes = wav(1, 16, 8);
        bytes.splice(12..12, *b"JUNK\x01\0\0\0A\0");
        let size = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        assert_eq!(WavInfo::parse(&bytes).unwrap().num_frames, 8);
        assert_eq!(apply_wav_gain(&bytes, 1.).unwrap(), wav(1, 16, 8));
        bytes[30] = 3;
        assert!(WavInfo::parse(&bytes).is_err());
        bytes[30] = 1;
        bytes[34..38].fill(0);
        assert!(WavInfo::parse(&bytes).is_err());
    }

    #[test]
    fn template_and_args() {
        let mut input = WavInfo::parse(&wav(2, 16, 8)).unwrap();
        let template = WemTemplateInfo::parse(TEMPLATE).unwrap();
        assert_eq!(
            template,
            WemTemplateInfo {
                codec: 0xffff,
                channels: 1,
                sample_rate: 48000
            }
        );
        assert!(matches!(
            WemTemplateInfo::parse(&wav(1, 16, 8)),
            Err(Error::UnsupportedCodec)
        ));
        for end in 0..TEMPLATE.len() {
            assert!(WemTemplateInfo::parse(&TEMPLATE[..end]).is_err());
        }
        let args = |input: &WavInfo| {
            build_encode_args(Path::new("a.wav"), Path::new("b.wem"), input, &template)
        };
        assert_eq!(
            args(&input),
            [
                "a.wav",
                "-o",
                "b.wem",
                "-q",
                "4",
                "-resample",
                "48000",
                "-downmix"
            ]
        );
        input.sample_rate = 48000;
        assert_eq!(
            args(&input),
            ["a.wav", "-o", "b.wem", "-q", "4", "-downmix"]
        );
        input.channels = 1;
        assert_eq!(args(&input), ["a.wav", "-o", "b.wem", "-q", "4"]);
    }

    #[test]
    fn missing_tool() {
        let dir = tempfile::tempdir().unwrap();
        let tools = ExternalTools {
            wav2wem: dir.path().join("absent"),
            vgmstream: dir.path().join("absent"),
        };
        assert!(matches!(
            tools.convert_wav_to_wem(&wav(1, 16, 8), TEMPLATE),
            Err(Error::Io(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn mock_tools_and_errors() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = |name: &str, code: &str| {
            let path = dir.path().join(name);
            fs::write(&path, format!("#!/bin/sh\n{code}\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            path
        };
        let mut tools = ExternalTools {
            wav2wem: script("encode", "cp \"$1\" \"$3\""),
            vgmstream: script("decode", "cp \"$3\" \"$2\""),
        };
        let bytes = wav(1, 16, 8);
        assert_eq!(tools.convert_wav_to_wem(&bytes, TEMPLATE).unwrap(), bytes);
        assert_eq!(tools.decode_wem_to_wav(&bytes).unwrap(), bytes);
        tools.vgmstream = script("fail", "echo invalid >&2; exit 2");
        let error = tools.convert_wav_to_wem(&bytes, TEMPLATE).unwrap_err();
        assert!(matches!(error, Error::Tool { detail, .. } if detail.contains("invalid")));
        tools.wav2wem = script("empty", "exit 0");
        assert!(
            matches!(tools.convert_wav_to_wem(&bytes, TEMPLATE), Err(Error::Tool { tool, .. }) if tool == tools.wav2wem)
        );
        let slow = script("slow", "exec sleep 5");
        assert!(matches!(
            run_tool(
                &slow,
                &[],
                &dir.path().join("output"),
                Duration::from_millis(50)
            ),
            Err(Error::Timeout(_))
        ));
    }
}
