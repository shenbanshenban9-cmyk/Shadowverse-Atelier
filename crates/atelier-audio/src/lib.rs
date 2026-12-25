//! 负责 Wwise `.pck`、`.bnk` 的解析、回写和音频编解码桥接。
//! 卡牌与语音资源的关联由 atelier-core 管理。

pub mod codec;
pub mod pck;
pub mod spine_events;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("不支持的语音包索引")]
    Package,
    #[error("语音银行损坏：{0}")]
    Bank(&'static str),
    #[error("语音资源超出格式长度限制")]
    Size,
    #[error("当前语音包缺少资源 {0:?}")]
    MissingMedia(pck::MediaKey),
    #[error("语音包重建验证失败")]
    Verification,
    #[error("请选择有效 WEM")]
    Wem,
    #[error("WAV 格式错误：{0}")]
    Wav(&'static str),
    #[error("此语音槽不是 Wwise Vorbis，暂不支持自动转换")]
    UnsupportedCodec,
    #[error("音频文件或进程错误：{0}")]
    Io(#[from] std::io::Error),
    #[error("{tool} 执行失败：{detail}")]
    Tool {
        tool: std::path::PathBuf,
        detail: String,
    },
    #[error("{0} 执行超时")]
    Timeout(std::path::PathBuf),
    #[error("主界面 Spine 语音字符串长度不匹配")]
    SpineLength,
    #[error("Spine JSON 解析失败：{0}")]
    Json(#[from] serde_json::Error),
    #[error("Spine 事件正则编译失败：{0}")]
    Regex(#[from] regex::Error),
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(offset..)?.first_chunk()?))
}
