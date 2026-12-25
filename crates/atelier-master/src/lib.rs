//! 资源流、客户端只读索引和 MasterMemory 编辑。

pub mod battle_field;
pub mod catalog;
pub mod crypto;
pub mod index;
pub mod master_memory;
pub mod rename;
pub mod rijndael256;
pub mod schema;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("资源密钥流为空")]
    EmptyKey,
    #[error("国际服 ProjectPrefs：{0}")]
    Prefs(&'static str),
    #[error("未找到 Persistent/meta 和 dat，请选择游戏安装文件夹或游戏 EXE")]
    Persistent,
    #[error("资源索引：{0}")]
    Index(&'static str),
    #[cfg(windows)]
    #[error("加载国际服 libnative.dll 或其接口失败：{0}")]
    Native(#[from] libloading::Error),
    #[error("文件读写失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite 资源索引读取失败：{0}")]
    Sql(#[from] rusqlite::Error),
    #[error("主表格式异常：{0}")]
    Format(&'static str),
    #[error("找不到主表 {0}")]
    MissingTable(String),
    #[error("主表 {table} 第 {column} 列缺失或类型错误（从 0 开始）")]
    Column { table: &'static str, column: usize },
    #[error("主表 MsgPack 解码失败：{0}")]
    Decode(#[from] rmpv::decode::Error),
    #[error("主表 MsgPack 编码失败：{0}")]
    Encode(#[from] rmpv::encode::Error),
    #[error("LZ4 解压失败：{0}")]
    Lz4(#[from] lz4_flex::block::DecompressError),
    #[error("卡库 JSON 转换失败：{0}")]
    Json(#[from] serde_json::Error),
    #[error("战场取景：{0}")]
    Fields(&'static str),
    #[error("改名：{0}")]
    Rename(&'static str),
    #[error("名称引用正则编译失败：{0}")]
    Regex(#[from] regex::Error),
}

#[cfg(test)]
const MASTER: &[u8] = include_bytes!("../../../shared/fixtures/generated/master_memory.bytes");
