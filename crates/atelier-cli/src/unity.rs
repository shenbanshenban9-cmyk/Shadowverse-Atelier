use atelier_unity::{
    bundle::MAX_ARCHIVE, flatten_bundle, write_tree, BundleArchive, BundleCompression, ClassId,
    Error, SerializedFile, TreeValue,
};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::json;
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, ValueEnum)]
enum Compression {
    Lz4,
    None,
}
#[derive(Args)]
pub struct Output {
    #[arg(long, value_enum, default_value = "lz4")]
    compression: Compression,
    #[arg(long)]
    out: PathBuf,
}
#[derive(Subcommand)]
pub enum Unity {
    Inspect {
        input: PathBuf,
    },
    EditText {
        input: PathBuf,
        #[arg(long, allow_negative_numbers = true)]
        path_id: i64,
        #[arg(long, allow_hyphen_values = true)]
        text: String,
        #[command(flatten)]
        output: Output,
    },
    CloneObject {
        input: PathBuf,
        #[arg(long)]
        source_file: String,
        #[arg(long, allow_negative_numbers = true)]
        path_id: i64,
        #[arg(long)]
        new_name: String,
        #[command(flatten)]
        output: Output,
    },
    Flatten {
        input: PathBuf,
        #[command(flatten)]
        output: Output,
    },
}
fn load(input: &Path) -> Result<BundleArchive> {
    let mut data = Vec::new();
    fs::File::open(input)?
        .take(MAX_ARCHIVE as u64 + 1)
        .read_to_end(&mut data)?;
    Ok(BundleArchive::parse(&data)?)
}
fn inspect(bundle: BundleArchive) -> Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    write!(out, "{{\"files\":[")?;
    for (i, entry) in bundle.files.into_iter().enumerate() {
        if i != 0 {
            write!(out, ",")?;
        }
        write!(
            out,
            "{{\"name\":{},\"flags\":{},\"objects\":[",
            json!(entry.name),
            entry.flags
        )?;
        let mut externals = Vec::new();
        if entry.is_serialized() {
            let file = SerializedFile::parse(&entry.data)?;
            for (idx, (&id, obj)) in file.objects().iter().enumerate() {
                let name = if file.types()[obj.type_index].schema.is_some() {
                    let tree = file.read_tree(id)?;
                    tree.optional("m_Name")
                        .map(TreeValue::as_str)
                        .transpose()?
                        .map(str::to_owned)
                } else {
                    None
                };
                if idx != 0 {
                    write!(out, ",")?;
                }
                serde_json::to_writer(
                    &mut out,
                    &json!({"path_id":id,"class_id":obj.class_id,"m_Name":name}),
                )?;
            }
            externals.extend(file.externals().iter().map(|e| e.path.clone()));
        }
        write!(out, "],\"externals\":")?;
        serde_json::to_writer(&mut out, &externals)?;
        write!(out, "}}")?;
    }
    writeln!(out, "]}}")?;
    out.flush()?;
    Ok(())
}
fn edit_text(bundle: &mut BundleArchive, id: i64, text: &str) -> Result<()> {
    let mut found = false;
    for entry in bundle.files.iter_mut().filter(|e| e.is_serialized()) {
        let mut file = SerializedFile::parse(&entry.data)?;
        if !file
            .objects()
            .get(&id)
            .is_some_and(|obj| obj.class_id == ClassId::TEXT_ASSET)
        {
            continue;
        }
        if found {
            return Err(Error::Invalid("ambiguous TextAsset PathID").into());
        }
        let mut tree = file.read_tree(id)?;
        tree.get_mut("m_Script")?.set_bytes(text)?;
        file.save_tree(id, &tree)?;
        entry.data = file.encode()?;
        found = true;
    }
    if !found {
        return Err(Error::Object(id).into());
    }
    Ok(())
}
fn embed_pixels(bundle: &BundleArchive, tree: &mut TreeValue) -> Result<()> {
    let Some(stream) = tree.optional_mut("m_StreamData") else {
        return Ok(());
    };
    let size = usize::try_from(stream.get("size")?.as_i64()?)?;
    if size == 0 {
        return Ok(());
    }
    let offset = usize::try_from(stream.get("offset")?.as_i64()?)?;
    let path = stream.get("path")?.as_str()?;
    let name = path.rsplit('/').next().unwrap_or(path);
    let pixels = bundle
        .files
        .iter()
        .find(|f| f.name == name)
        .and_then(|f| f.data.get(offset..))
        .and_then(|data| data.get(..size))
        .ok_or(Error::Invalid("texture stream range"))?;
    stream.get_mut("offset")?.set_i64(0)?;
    stream.get_mut("size")?.set_i64(0)?;
    stream.get_mut("path")?.set_str("")?;
    tree.get_mut("image data")?.set_bytes(pixels)?;
    Ok(())
}
impl Unity {
    pub fn run(self) -> Result<()> {
        let mut bundle = load(match &self {
            Self::Inspect { input }
            | Self::EditText { input, .. }
            | Self::CloneObject { input, .. }
            | Self::Flatten { input, .. } => input,
        })?;
        let output = match self {
            Self::Inspect { .. } => return inspect(bundle),
            Self::EditText {
                path_id,
                text,
                output,
                ..
            } => {
                edit_text(&mut bundle, path_id, &text)?;
                output
            }
            Self::CloneObject {
                source_file,
                path_id,
                new_name,
                output,
                ..
            } => {
                let index = bundle
                    .files
                    .iter()
                    .position(|e| e.name == source_file && e.is_serialized())
                    .ok_or(Error::Invalid("source CAB"))?;
                let mut file = SerializedFile::parse(&bundle.files[index].data)?;
                let mut tree = file.read_tree(path_id)?;
                tree.get_mut("m_Name")?.set_str(&new_name)?;
                if matches!(
                    file.objects()[&path_id].class_id,
                    ClassId::TEXTURE_2D | ClassId::CUBEMAP
                ) {
                    embed_pixels(&bundle, &mut tree)?;
                }
                file.clone_object(path_id, write_tree(&tree)?)?;
                bundle.files[index].data = file.encode()?;
                output
            }
            Self::Flatten { output, .. } => {
                flatten_bundle(&mut bundle)?;
                output
            }
        };
        let compression = match output.compression {
            Compression::None => BundleCompression::None,
            Compression::Lz4 => BundleCompression::Lz4,
        };
        fs::write(output.out, bundle.encode(compression)?)?;
        Ok(())
    }
}
