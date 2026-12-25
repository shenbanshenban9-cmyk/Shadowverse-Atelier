use super::StageRecipe;
use crate::{
    bundles::*,
    texture_io::{crypt, load_original_bundle, unpack},
    AtelierContext, Result,
};
use anyhow::{ensure, Context};
use atelier_tex::{cubemap::*, read_png};
use atelier_unity::{BundleArchive, BundleCompression, ClassId as C, SerializedFile, TreeValue};
use std::collections::{BTreeMap, BTreeSet};
type Files = BTreeMap<usize, SerializedFile>;
fn parse(bundle: &BundleArchive) -> Result<Files> {
    cabs(bundle)
        .map(|(i, e)| Ok((i, SerializedFile::parse(&e.data)?)))
        .collect()
}
fn xyz(t: &TreeValue) -> Result<[f32; 3]> {
    Ok([
        t.get("x")?.as_f32()?,
        t.get("y")?.as_f32()?,
        t.get("z")?.as_f32()?,
    ])
}
fn camera_rotation(ctx: &AtelierContext, stage: u32) -> Result<Mat3> {
    let scene = load_original_bundle(ctx, &super::scenes(stage)[0])?;
    for file in parse(&scene)?.values() {
        for id in ids(file, C::MONO_BEHAVIOUR) {
            if let Some(v) = file.read_tree(id)?.optional("_cameraRotation") {
                let [x, y, z] = xyz(v)?;
                return Ok(unity_euler_deg_to_mat3(x, y, z));
            }
        }
    }
    anyhow::bail!("场地缺少对局相机参数")
}
pub fn camera_basis(ctx: &AtelierContext, stage: u32) -> Result<Mat3> {
    if stage == 101 {
        return Ok(STAGE_101_BASIS);
    }
    let name = format!("Work/FieldTest/BattleViewCameraSetting/BattleView_BGb{stage:05}");
    let (env, setting) = if ctx.assets.contains_key(&name) {
        (load_original_bundle(ctx, &name)?, None)
    } else {
        (
            load_original_bundle(ctx, "Scenes/Battle")?,
            Some(camera_rotation(ctx, stage)?),
        )
    };
    let files = parse(&env)?;
    let label = |i: usize, t: &TreeValue| -> Result<String> {
        let (fid, pid) = ptr(t.get("m_GameObject")?)?;
        let owner = resolve(&env, i, &files[&i], fid)?;
        Ok(files[&owner]
            .read_tree(pid)?
            .get("m_Name")?
            .as_str()?
            .to_owned())
    };
    for (&index, file) in &files {
        for id in ids(file, C::TRANSFORM) {
            if label(index, &file.read_tree(id)?)? != "BattleFieldCamera" {
                continue;
            }
            let mut seen = BTreeSet::new();
            let mut chain = vec![];
            let (mut i, mut pid) = (index, id);
            while pid != 0 {
                ensure!(seen.insert((i, pid)), "相机父节点循环引用");
                let tree = files[&i].read_tree(pid)?;
                let q = tree.get("m_LocalRotation")?;
                let [x, y, z] = xyz(q)?;
                let mut rot = quat_to_mat3(Quat {
                    x,
                    y,
                    z,
                    w: q.get("w")?.as_f32()?,
                });
                if let Some(matrix) = setting {
                    if label(i, &tree)? == "CameraRoot" {
                        rot = matrix;
                    }
                }
                chain.push(rot);
                let (fid, parent) = ptr(tree.get("m_Father")?)?;
                if parent != 0 {
                    i = resolve(&env, i, &files[&i], fid)?;
                }
                pid = parent;
            }
            return Ok(compose_camera_basis(&chain));
        }
    }
    anyhow::bail!("缺少 BattleFieldCamera")
}
fn flag(t: &mut TreeValue, key: &str, value: bool) -> Result<()> {
    if let Some(v) = t.optional_mut(key) {
        v.set_bool(value)?;
    }
    Ok(())
}
fn override_value(tree: &mut TreeValue, key: &str, value: f32) -> Result<()> {
    if let Some(t) = tree.optional_mut(key) {
        t.get_mut("m_OverrideState")?.set_bool(true)?;
        let v = t.get_mut("m_Value")?;
        match key {
            "mode" => v.set_i64(0)?,
            "threshold" => v.set_f32(v.as_f32()?.max(value))?,
            _ => v.set_f32(value)?,
        }
    }
    Ok(())
}
fn neutralize_post_processing(tree: &mut TreeValue, script: &str, pe: f32) -> Result<bool> {
    match script {
        "Bloom" => override_value(tree, "threshold", 1.15)?,
        "Tonemapping" => override_value(tree, "mode", 0.)?,
        "ColorAdjustments" => {
            flag(tree, "active", true)?;
            flag(tree, "m_Enabled", true)?;
            override_value(tree, "postExposure", pe)?;
            for key in ["contrast", "saturation"] {
                override_value(tree, key, 0.)?;
            }
            if let Some(filter) = tree.optional_mut("colorFilter") {
                flag(filter, "m_OverrideState", false)?;
            }
        }
        "Vignette" => override_value(tree, "intensity", 0.)?,
        "BattleExposureController" => {
            for (key, val) in [("_activeExposureValue", pe), ("_deactiveExposureValue", 0.)] {
                if let Some(v) = tree.optional_mut(key) {
                    v.set_f32(val)?;
                }
            }
        }
        "LiftGammaGain"
        | "WhiteBalance"
        | "ColorLookup"
        | "SplitToning"
        | "ShadowsMidtonesHighlights"
        | "ChannelMixer"
        | "ChromaticAberration" => flag(tree, "active", false)?,
        _ => return Ok(false),
    }
    Ok(true)
}
fn disable_scene(env: &BundleArchive, files: &mut Files, neutral: bool, pe: f32) -> Result<()> {
    // Unity class IDs for TrailRenderer, LineRenderer, Terrain and BillboardRenderer.
    const RENDERERS: [i32; 7] = [
        C::MESH_RENDERER,
        C::SKINNED_MESH_RENDERER,
        C::PARTICLE_SYSTEM_RENDERER,
        96,
        120,
        218,
        227,
    ];
    for (i, _) in cabs(env) {
        let objects: Vec<_> = files[&i]
            .objects()
            .iter()
            .map(|(&id, o)| (id, o.class_id))
            .collect();
        for (id, class) in objects {
            if RENDERERS.contains(&class) {
                let mut t = files[&i].read_tree(id)?;
                t.get_mut("m_Enabled")?.set_bool(false)?;
                files.get_mut(&i).unwrap().save_tree(id, &t)?;
            }
            if neutral && class == C::MONO_BEHAVIOUR {
                let mut t = files[&i].read_tree(id)?;
                let (fid, pid) = t
                    .optional("m_Script")
                    .map(ptr)
                    .transpose()?
                    .unwrap_or_default();
                let script = if pid != 0 {
                    let Ok(owner) = resolve(env, i, &files[&i], fid) else {
                        continue;
                    };
                    files[&owner]
                        .read_tree(pid)?
                        .get("m_Name")?
                        .as_str()?
                        .to_owned()
                } else {
                    t.optional("m_Name")
                        .map(TreeValue::as_str)
                        .transpose()?
                        .unwrap_or("")
                        .to_owned()
                };
                if neutralize_post_processing(&mut t, &script, pe)? {
                    files.get_mut(&i).unwrap().save_tree(id, &t)?;
                }
            }
        }
    }
    Ok(())
}
fn find_or_clone(file: &mut SerializedFile, class: i32, name: &str) -> Result<i64> {
    let candidates = ids(file, class);
    for &id in &candidates {
        if file.read_tree(id)?.get("m_Name")?.as_str()? == name {
            return Ok(id);
        }
    }
    let &id = candidates.first().context("场地缺少可用的材质或纹理模板")?;
    Ok(file.clone_object(id, file.raw_object(id)?.to_vec())?)
}
fn skybox(env: &BundleArchive, files: &mut Files) -> Result<(usize, i64)> {
    let (i, id) = files
        .iter()
        .find_map(|(&i, f)| ids(f, C::RENDER_SETTINGS).first().map(|&id| (i, id)))
        .context("场地缺少 RenderSettings")?;
    let mut settings = files[&i].read_tree(id)?;
    let p = settings.get_mut("m_SkyboxMaterial")?;
    let (fid, pid) = ptr(p)?;
    if pid != 0 {
        if let Ok(cab) = resolve(env, i, &files[&i], fid) {
            if files[&cab]
                .objects()
                .get(&pid)
                .is_some_and(|o| o.class_id == C::MATERIAL)
            {
                return Ok((cab, pid));
            }
        }
    }
    let (&cab, file) = files
        .iter_mut()
        .find(|(_, f)| !ids(f, C::MATERIAL).is_empty() && !ids(f, C::CUBEMAP).is_empty())
        .context("场地缺少天空盒容器")?;
    let mid = find_or_clone(file, C::MATERIAL, "CraftStageSkyboxMat")?;
    let rs = files.get_mut(&i).unwrap();
    let index = if i == cab {
        0
    } else {
        ensure_external(rs, &env.files[cab].name)?
    };
    set_ptr(p, (index, mid))?;
    rs.save_tree(id, &settings)?;
    Ok((cab, mid))
}
fn pair(array: &TreeValue, key: &str) -> Result<TreeValue> {
    let mut t = array.empty_element()?;
    t.get_mut("first")?.set_str(key)?;
    Ok(t)
}
fn material(t: &mut TreeValue, shader: (i32, i64), cube: i64) -> Result<()> {
    t.get_mut("m_Name")?.set_str("CraftStageSkyboxMat")?;
    set_ptr(t.get_mut("m_Shader")?, shader)?;
    let props = t.get_mut("m_SavedProperties")?;
    let arr = props.get_mut("m_TexEnvs")?;
    let mut tex = pair(arr, "_Tex")?;
    let v = tex.get_mut("second")?;
    set_ptr(v.get_mut("m_Texture")?, (0, cube))?;
    for axis in ["x", "y"] {
        v.get_mut("m_Scale")?.get_mut(axis)?.set_f32(1.)?;
    }
    *arr.array_elements_mut()? = vec![tex];
    let arr = props.get_mut("m_Floats")?;
    arr.array_elements_mut()?.clear();
    for (k, v) in [("_Exposure", 1.), ("_Rotation", 0.)] {
        let mut p = pair(arr, k)?;
        p.get_mut("second")?.set_f32(v)?;
        arr.array_elements_mut()?.push(p);
    }
    let arr = props.get_mut("m_Colors")?;
    let mut color = pair(arr, "_Tint")?;
    for channel in ["r", "g", "b", "a"] {
        color
            .get_mut("second")?
            .get_mut(channel)?
            .set_f32(if channel == "a" { 1. } else { 0.5 })?;
    }
    *arr.array_elements_mut()? = vec![color];
    for key in [
        "m_ShaderKeywords",
        "m_ValidKeywords",
        "m_InvalidKeywords",
        "disabledShaderPasses",
        "m_DisabledShaderPasses",
        "stringTagMap",
    ] {
        if let Some(v) = t.optional_mut(key) {
            *v = TreeValue::empty(v.node())?;
        }
    }
    if let Some(v) = t.optional_mut("m_CustomRenderQueue") {
        v.set_i64(-1)?;
    }
    flag(t, "m_EnableInstancingVariants", false)
}
pub(super) struct Backdrop {
    stage: u32,
    size: i64,
    format: i64,
    faces: Vec<u8>,
    shader: (String, i64),
}
impl Backdrop {
    pub(super) fn project(
        ctx: &AtelierContext,
        stage: u32,
        raw: &[u8],
        o: &StageRecipe,
    ) -> Result<Self> {
        o.check()?;
        let image = read_png(raw)?;
        let size = if o.compatibility {
            o.compatibility_size
        } else if image.width() > 1600 {
            4096
        } else {
            2048
        };
        let size = size.min(o.max_face_size.unwrap_or(size));
        let shader = shader_names(&load_original_bundle(ctx, "shader")?)?
            .remove("Skybox/Cubemap")
            .and_then(|v| v.into_iter().next())
            .context("缺少场地天空盒着色器")?;
        let faces =
            project_cubemap_faces(&image, camera_basis(ctx, stage)?, size, o.compatibility)?;
        Ok(Self {
            stage,
            size: size.into(),
            format: if o.compatibility { 4 } else { 10 },
            faces,
            shader,
        })
    }
    fn write_cube(&self, file: &mut SerializedFile, id: i64) -> Result<()> {
        let mut t = file.read_tree(id)?;
        t.get_mut("m_Name")?.set_str("CraftStageBackdrop")?;
        for (key, value) in [
            ("m_Width", self.size),
            ("m_Height", self.size),
            ("m_ColorSpace", 1),
            ("m_TextureFormat", self.format),
            ("m_ImageCount", 6),
            ("m_MipCount", 1),
            ("m_CompleteImageSize", (self.faces.len() / 6) as i64),
        ] {
            t.get_mut(key)?.set_i64(value)?;
        }
        flag(&mut t, "m_IsReadable", false)?;
        if let Some(v) = t.optional_mut("m_TextureSettings") {
            for key in [
                "m_FilterMode",
                "m_Aniso",
                "m_WrapMode",
                "m_WrapU",
                "m_WrapV",
                "m_WrapW",
            ] {
                if let Some(k) = v.optional_mut(key) {
                    k.set_i64(1)?;
                }
            }
            if let Some(k) = v.optional_mut("m_MipBias") {
                k.set_f32(0.)?;
            }
        }
        if let Some(v) = t.optional_mut("m_StreamData") {
            *v = TreeValue::empty(v.node())?;
        }
        t.get_mut("image data")?.set_bytes(&self.faces)?;
        file.save_tree(id, &t)?;
        Ok(())
    }
    pub(super) fn rebuild(
        &self,
        ctx: &AtelierContext,
        name: &str,
        current: &[u8],
        o: &StageRecipe,
    ) -> Result<Vec<u8>> {
        let mut env = unpack(ctx, name, current)?;
        let mut files = parse(&env)?;
        let (i, mid) = skybox(&env, &mut files)?;
        let file = files.get_mut(&i).unwrap();
        let cube = find_or_clone(file, C::CUBEMAP, "CraftStageBackdrop")?;
        self.write_cube(file, cube)?;
        let fid = ensure_external(file, &self.shader.0)?;
        let mut t = file.read_tree(mid)?;
        material(&mut t, (fid, self.shader.1), cube)?;
        file.save_tree(mid, &t)?;
        disable_scene(
            &env,
            &mut files,
            o.neutral_post || super::requires_post_fix(self.stage),
            o.post_exposure,
        )?;
        for (i, f) in files {
            env.files[i].data = f.encode()?;
        }
        let packed = env.encode(BundleCompression::Lz4)?;
        drop(env);
        let check = BundleArchive::parse(&packed)?;
        let t = SerializedFile::parse(&check.files[i].data)?.read_tree(cube)?;
        let pixels = self.size * self.size;
        let face_bytes = if self.format == 4 {
            pixels * 4
        } else {
            pixels / 2
        };
        ensure!(
            t.get("m_Name")?.as_str()? == "CraftStageBackdrop"
                && t.get("image data")?.bytes()?.len() as i64 == 6 * face_bytes
                && t.get("m_TextureFormat")?.as_i64()? == self.format
                && t.get("m_CompleteImageSize")?.as_i64()? == face_bytes,
            "天空盒写回校验失败"
        );
        crypt(ctx, name, &packed)
    }
}
pub fn rebuild_reduced_stage(
    ctx: &AtelierContext,
    asset_name: &str,
    current_encrypted: &[u8],
    image_png: &[u8],
    options: &StageRecipe,
) -> Result<Vec<u8>> {
    let stage = asset_name
        .strip_prefix("Scenes/BGb")
        .and_then(|s| s.split_once('_'))
        .context("无效场地资源")?
        .0
        .parse()?;
    ensure!(
        super::scenes(stage).iter().any(|s| s == asset_name),
        "无效场地资源"
    );
    Backdrop::project(ctx, stage, image_png, options)?.rebuild(
        ctx,
        asset_name,
        current_encrypted,
        options,
    )
}
