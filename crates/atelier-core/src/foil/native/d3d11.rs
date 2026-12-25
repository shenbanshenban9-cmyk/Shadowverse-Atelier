//! The windows crate's COM interfaces own their references and call IUnknown::Release
//! on drop. Keep the DLL loaded until all interfaces, including the context, drop.
use super::*;
use preview::{Source, FPS, FRAMES};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
use windows::{
    core::{s, w, HRESULT, PCSTR},
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        Graphics::{Direct3D::*, Direct3D11::*, Dxgi::Common::*},
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
    },
};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 386;
struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: one owned LoadLibraryW reference, dropped after the device.
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}

type CreateDevice = unsafe extern "system" fn(
    *mut c_void,
    D3D_DRIVER_TYPE,
    HMODULE,
    u32,
    *const D3D_FEATURE_LEVEL,
    u32,
    u32,
    *mut Option<ID3D11Device>,
    *mut D3D_FEATURE_LEVEL,
    *mut Option<ID3D11DeviceContext>,
) -> HRESULT;
fn device(library: &Library) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    // SAFETY: signature of the system D3D11CreateDevice export. Option<COM>
    // uses the nullable pointer ABI of the generated windows bindings.
    unsafe {
        let proc =
            GetProcAddress(library.0, s!("D3D11CreateDevice")).context("缺少 D3D11CreateDevice")?;
        let create: CreateDevice = std::mem::transmute(proc);
        let init = |driver| -> Result<_> {
            let (mut dev, mut ctx) = (None, None);
            create(
                null_mut(),
                driver,
                HMODULE::default(),
                0,
                null(),
                0,
                D3D11_SDK_VERSION,
                &mut dev,
                null_mut(),
                &mut ctx,
            )
            .ok()?;
            Ok((
                dev.context("D3D11 设备为空")?,
                ctx.context("D3D11 上下文为空")?,
            ))
        };
        init(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| init(D3D_DRIVER_TYPE_WARP))
    }
}

fn texture(
    dev: &ID3D11Device,
    flags: D3D11_BIND_FLAG,
    image: Option<&RgbaImage>,
) -> Result<ID3D11Texture2D> {
    let (width, height) = image.map_or((WIDTH, HEIGHT), RgbaImage::dimensions);
    let staging = flags.0 == 0;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: if staging {
            D3D11_USAGE_STAGING
        } else {
            D3D11_USAGE_DEFAULT
        },
        BindFlags: flags.0 as u32,
        CPUAccessFlags: if staging {
            D3D11_CPU_ACCESS_READ.0 as u32
        } else {
            0
        },
        MiscFlags: 0,
    };
    let flipped = image.map(image::imageops::flip_vertical);
    let data = flipped.as_ref().map(|img| D3D11_SUBRESOURCE_DATA {
        pSysMem: img.as_ptr().cast(),
        SysMemPitch: width * 4,
        SysMemSlicePitch: 0,
    });
    let mut tex = None;
    // SAFETY: one subresource, tightly packed RGBA8 pixels live through the call.
    unsafe {
        dev.CreateTexture2D(&desc, data.as_ref().map(std::ptr::from_ref), Some(&mut tex))?;
    }
    tex.context("D3D11 创建贴图失败")
}

fn bind_quad(dev: &ID3D11Device, ctx: &ID3D11DeviceContext, pass: &ShaderPass) -> Result<()> {
    let code = &pass.vertex.dxbc;
    let inputs = input_signature(code)?;
    let elements: Vec<_> = inputs
        .iter()
        .enumerate()
        .map(|(i, e)| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(e.semantic.as_ptr().cast()),
            SemanticIndex: e.index,
            Format: DXGI_FORMAT(e.format),
            AlignedByteOffset: i as u32 * 16,
            ..Default::default()
        })
        .collect();
    let vertices = quad_vertices(&inputs);
    let stride = inputs.len() as u32 * 16;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: stride * 4,
        BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
        ..Default::default()
    };
    let initial = D3D11_SUBRESOURCE_DATA {
        pSysMem: vertices.as_ptr().cast(),
        ..Default::default()
    };
    let (mut vs, mut ps, mut layout, mut vb) = (None, None, None, None);
    // SAFETY: the C strings, DXBC slices and four complete vertices remain
    // live until Create* returns. The context retains each bound interface.
    unsafe {
        dev.CreateVertexShader(code, None, Some(&mut vs))?;
        dev.CreatePixelShader(&pass.pixel.dxbc, None, Some(&mut ps))?;
        ctx.VSSetShader(vs.as_ref(), None);
        ctx.PSSetShader(ps.as_ref(), None);
        dev.CreateInputLayout(&elements, code, Some(&mut layout))?;
        ctx.IASetInputLayout(layout.as_ref());
        dev.CreateBuffer(&desc, Some(&initial), Some(&mut vb))?;
        ctx.IASetVertexBuffers(0, 1, Some(&vb), Some(&stride), Some(&0));
        ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
    }
    Ok(())
}

fn bind_maps(
    dev: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    source: &mut Source<'_>,
    face: &RgbaImage,
    layout: &Layout,
) -> Result<()> {
    for (name, binding) in &layout.bindings {
        let Binding::Resource {
            slot,
            sampler,
            dimension: 4,
            ..
        } = *binding
        else {
            continue;
        };
        ensure!(
            (0..128).contains(&slot) && sampler < 16,
            "贴图或采样器槽位越界"
        );
        let main = name == "_MainTex";
        let owned;
        let img = if main {
            face
        } else {
            owned = source
                .texture(name)?
                .map(|(_, img)| img)
                .unwrap_or_else(|| RgbaImage::from_pixel(1, 1, Rgba([0, 0, 0, 255])));
            &owned
        };
        let tex = texture(dev, D3D11_BIND_SHADER_RESOURCE, Some(img))?;
        // SAFETY: view and sampler belong to this device, slot bounds checked above.
        unsafe {
            let mut srv = None;
            dev.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
            ctx.PSSetShaderResources(slot as u32, Some(&[srv]));
            if sampler >= 0 {
                let addr = if main || name.starts_with("_MaskTex") {
                    D3D11_TEXTURE_ADDRESS_CLAMP
                } else {
                    D3D11_TEXTURE_ADDRESS_WRAP
                };
                let settings = D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: addr,
                    AddressV: addr,
                    AddressW: addr,
                    MaxAnisotropy: 1,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    ..Default::default()
                };
                let mut state = None;
                dev.CreateSamplerState(&settings, Some(&mut state))?;
                ctx.PSSetSamplers(sampler as u32, Some(&[state]));
            }
        }
    }
    Ok(())
}

fn bind_stages(
    dev: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    pass: &ShaderPass,
    source: &mut Source<'_>,
    face: &RgbaImage,
) -> Result<Vec<(ID3D11Buffer, Constants)>> {
    let mut buffers = Vec::new();
    for (stage, pixel) in [(&pass.vertex, false), (&pass.pixel, true)] {
        let layout = stage_bindings(&stage.parameters, &stage.common, &pass.names)?;
        for (name, fields) in &layout.buffers {
            let Some(&Binding::Buffer { slot, .. }) = layout.bindings.get(name) else {
                continue;
            };
            ensure!((0..14).contains(&slot), "常量缓冲槽位越界");
            let constants = Constants::new(fields, &source.values)?;
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: constants.data.len() as u32,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            let mut buffer = None;
            // SAFETY: 16-byte aligned size, initialized by UpdateSubresource before drawing.
            unsafe {
                dev.CreateBuffer(&desc, None, Some(&mut buffer))?;
                let binding = Some(std::slice::from_ref(&buffer));
                if pixel {
                    ctx.PSSetConstantBuffers(slot as u32, binding);
                } else {
                    ctx.VSSetConstantBuffers(slot as u32, binding);
                }
            }
            buffers.push((buffer.context("D3D11 创建常量缓冲失败")?, constants));
        }
        if pixel {
            bind_maps(dev, ctx, source, face, &layout)?;
        }
    }
    Ok(buffers)
}

fn readback(ctx: &ID3D11DeviceContext, staging: &ID3D11Texture2D) -> Result<RgbaImage> {
    let mut frame = RgbaImage::new(WIDTH, HEIGHT);
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: staging has CPU read access. Read only the initialized RGBA bytes
    // of each row while mapped, excluding any driver-specific pitch padding.
    unsafe {
        ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let valid = !map.pData.is_null() && map.RowPitch >= WIDTH * 4;
        if valid {
            for (y, row) in frame
                .as_chunks_mut::<{ WIDTH as usize * 4 }>()
                .0
                .iter_mut()
                .enumerate()
            {
                let p = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
                row.copy_from_slice(std::slice::from_raw_parts(p, WIDTH as usize * 4));
            }
        }
        ctx.Unmap(staging, 0);
        ensure!(valid, "无效的 D3D11 读回布局");
    }
    // The reference preview drops render-target alpha after readback.
    for p in frame.pixels_mut() {
        p[3] = 255;
    }
    Ok(frame)
}

pub(in crate::foil) fn render(
    core: &AtelierContext,
    source: &mut Source<'_>,
    face: &RgbaImage,
) -> Result<FoilPreviewSequence> {
    let passes = shader_passes(&load_bundle(core, "shader")?, &source.material)?;
    let pass = passes.first().context("缺少着色器 Pass")?;
    // Sample the same input texels as the live editor. Only the render target
    // is portrait-shaped. Resampling the input first blurs distortion detail.
    let bounded;
    let face = if face.width().max(face.height()) > 4096 {
        let scale = 4096.0 / f64::from(face.width().max(face.height()));
        bounded = resize_lanczos3(
            face,
            (f64::from(face.width()) * scale).round().max(1.0) as u32,
            (f64::from(face.height()) * scale).round().max(1.0) as u32,
        )?;
        &bounded
    } else {
        face
    };
    // SAFETY: static, terminated system DLL name. Library outlives all COM objects.
    let library = Library(unsafe { LoadLibraryW(w!("d3d11.dll"))? });
    let (dev, ctx) = device(&library)?;
    bind_quad(&dev, &ctx, pass)?;
    let target = texture(&dev, D3D11_BIND_RENDER_TARGET, None)?;
    let staging = texture(&dev, D3D11_BIND_FLAG(0), None)?;
    let mut view = None;
    // SAFETY: matching device, target and viewport dimensions.
    unsafe {
        dev.CreateRenderTargetView(&target, None, Some(&mut view))?;
        ctx.OMSetRenderTargets(Some(std::slice::from_ref(&view)), None);
        ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
            Width: WIDTH as f32,
            Height: HEIGHT as f32,
            MaxDepth: 1.,
            ..Default::default()
        }]));
    }
    let view = view.context("D3D11 创建渲染目标失败")?;
    let mut buffers = bind_stages(&dev, &ctx, pass, source, face)?;
    let mut frames = Vec::with_capacity(FRAMES);
    for i in 0..FRAMES {
        // SAFETY: each source covers its buffer's exact ByteWidth. The quad has
        // four vertices and both textures have the same dimensions and format.
        unsafe {
            for (buf, constants) in &mut buffers {
                constants.update_time(i as f32 / FPS as f32);
                ctx.UpdateSubresource(&*buf, 0, None, constants.data.as_ptr().cast(), 0, 0);
            }
            ctx.ClearRenderTargetView(&view, &[0., 0., 0., 1.]);
            ctx.Draw(4, 0);
            ctx.CopyResource(&staging, &target);
        }
        let frame = readback(&ctx, &staging)?;
        ensure!(
            i != 0 || frame.pixels().any(|p| p[0] | p[1] | p[2] != 0),
            "原版着色器输出为空"
        );
        frames.push(frame);
    }
    Ok(FoilPreviewSequence {
        width: WIDTH,
        height: HEIGHT,
        fps: FPS,
        backend: FoilPreviewBackend::Direct3D,
        frames,
    })
}
