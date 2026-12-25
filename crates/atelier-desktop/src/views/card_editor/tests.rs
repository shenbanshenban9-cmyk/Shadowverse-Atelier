use super::*;
use crate::views::library::Library;
use atelier_audio::pck::MediaKey;
use atelier_core::cards::{SlotDescriptor, VariantFace};

fn card() -> CardSummary {
    CardSummary {
        id: 10734120,
        name: "卡牌".into(),
        art: "100".into(),
        typ: 1,
        rar: 3,
        pack: "卡包".into(),
        variants: true,
        ..Default::default()
    }
}
pub(crate) fn sample() -> OpenedCard {
    let mut data = OpenedCard {
        card: card(),
        original_name: "原始名称".into(),
        ..Default::default()
    };
    let coords = [1., 1., 0., 0., 1., 1., 0., 0., 1., 1., 0., 0.];
    data.fields.insert(0, Ok((coords, coords)));
    data.faces.push(VariantFace {
        label: "异画".into(),
        variant: 1,
        state: 0,
        art: "102".into(),
        resource: None,
    });
    for (i, kind) in [
        SlotKind::Face,
        SlotKind::Face,
        SlotKind::Header,
        SlotKind::Layer(atelier_core::card_layers::LayerRole::Front),
        SlotKind::Voice,
    ]
    .into_iter()
    .enumerate()
    {
        let image = kind != SlotKind::Voice;
        data.slots.push(SlotDescriptor {
            kind,
            label: format!("槽位 {i}"),
            asset: format!("asset{i}"),
            art: format!("{}", 100 + i),
            variant: 0,
            state: u8::from(i == 1),
            size: image.then_some((64, 64)),
            has_foil: kind == SlotKind::Face,
            media_key: (!image).then_some(MediaKey {
                bank: 1,
                media: None,
            }),
            clip: (!image).then_some(1),
        });
        if image {
            let image = egui::ColorImage::filled([64, 64], egui::Color32::WHITE);
            data.images.insert(
                i,
                SlotImages {
                    current: image.clone(),
                    original: image.clone(),
                    mask: (kind == SlotKind::Header).then_some(image),
                },
            );
        }
    }
    data.slots[2].art = "100".into();
    data.slots[4].label = "进化后攻击时 · 1".into();
    for state in 0..3 {
        let img = egui::ColorImage::filled([8, 8], egui::Color32::TRANSPARENT);
        data.frames.insert(state, (img.clone(), img));
    }
    data
}
fn add_variant(data: &mut OpenedCard, group: u32, header: bool) {
    for kind in [SlotKind::Face, SlotKind::Header] {
        if !header && kind == SlotKind::Header {
            continue;
        }
        let index = data.slots.len();
        data.slots.push(SlotDescriptor {
            kind,
            art: format!("{}", 100 + 2 * group),
            asset: format!("asset{index}"),
            variant: group,
            state: 0,
            size: Some((64, 64)),
            label: format!("异画 {group}"),
            has_foil: false,
            media_key: None,
            clip: None,
        });
        let img = egui::ColorImage::filled([64, 64], egui::Color32::BLUE);
        data.images.insert(
            index,
            SlotImages {
                current: img.clone(),
                original: img,
                mask: None,
            },
        );
    }
}
#[test]
fn complete_groups_and_audio_prompt() {
    let ctx = egui::Context::default();
    let mut data = sample();
    add_variant(&mut data, 1, false);
    assert!(complete_variant_groups(&data.slots).is_empty());
    add_variant(&mut data, 2, true);
    let mut editor = CardEditor::new(&ctx, data);
    editor.choose_variant();
    assert!(matches!(editor.modal, Some(Modal::AskVoice(2))));
    let mut data = sample();
    add_variant(&mut data, 1, true);
    add_variant(&mut data, 2, true);
    let mut editor = CardEditor::new(&ctx, data);
    editor.choose_variant();
    assert!(matches!(editor.modal, Some(Modal::Variants)));
}
#[test]
fn fallback_changes_only_missing_donors_and_resumes_correct_destination() {
    let ctx = egui::Context::default();
    let mut editor = CardEditor::new(&ctx, sample());
    editor
        .draft
        .foils
        .insert("101".into(), FoilAction::CommonSilk);
    for choice in [None, Some(true), Some(false)] {
        let donor = FoilAction::DonorArt("102".into());
        editor.draft.foils.insert("100".into(), donor.clone());
        editor.receive(
            &ctx,
            CardOutput::MissingFoils {
                arts: vec!["100".into()],
                cross: choice == Some(true),
            },
        );
        let Some(Modal::Fallback { arts, cross }) = editor.modal.take() else {
            panic!()
        };
        if let Some(common) = choice {
            let Some(WorkerCommand::ApplyCardEdits { cross, request, .. }) =
                editor.fallback(&arts, common, cross)
            else {
                panic!()
            };
            assert_eq!(cross, common);
            assert_eq!(
                request.foils.get("100"),
                common.then_some(&FoilAction::Common)
            );
            assert_eq!(request.foils["101"], FoilAction::CommonSilk);
        } else {
            assert_eq!(editor.draft.foils["100"], donor);
        }
    }
}
#[test]
fn restored_evolution_preserves_pending_normal_framing() {
    let ctx = egui::Context::default();
    let mut editor = CardEditor::new(&ctx, sample());
    let (before, _) = *editor.data.fields[&0].as_ref().unwrap();
    let mut after = before;
    after[2] = 0.1;
    after[6] = 0.2;
    after[10] = 0.3;
    editor.draft.field = Some(atelier_core::cards::CropEdit {
        before,
        after,
        states: None,
        compatible: None,
    });
    field_editor::restore(&mut editor, 1);
    let patch = editor.draft.field.as_ref().unwrap();
    assert_eq!(patch.after[2], 0.1);
    assert_eq!(&patch.after[4..], &before[4..]);
    field_editor::restore(&mut editor, 0);
    assert!(editor.draft.field.is_none());
}
#[test]
fn foil_preview_releases_textures_and_idle_timer_on_escape() {
    let ctx = egui::Context::default();
    let mut editor = CardEditor::new(&ctx, sample());
    editor.modal = Some(Modal::Foil(FoilModal::new(0)));
    let mut loaded = false;
    let mut freed = false;
    for step in 0..12 {
        let mut input = egui::RawInput {
            time: Some(step as f64 * 0.1),
            ..Default::default()
        };
        if step == 6 {
            input.events.push(egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            });
        }
        let output = ctx.run(input, |ctx| {
            if let Some(WorkerCommand::LoadFoilPreview { reply, .. }) = editor.modal(ctx, false) {
                assert!(reply
                    .send(Ok(FoilFrames {
                        backend: atelier_core::foil::FoilPreviewBackend::SoftwareLayers,
                        fps: 24,
                        frames: vec![egui::ColorImage::filled([8, 8], egui::Color32::WHITE); 3]
                    }))
                    .is_ok());
                loaded = true;
            }
        });
        let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        if step == 5 {
            assert!(loaded && delay <= std::time::Duration::from_secs_f64(1. / 24.));
        }
        if step >= 6 {
            freed |= !output.textures_delta.free.is_empty();
        }
        if step == 11 {
            assert!(!editor.has_modal() && freed);
            assert_eq!(delay, std::time::Duration::MAX);
        }
    }
}
#[test]
fn library_editor_and_dialogs_render_without_a_display() {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        egui::__run_test_ctx(|ctx| {
            apply_theme(ctx, mode);
            let worker = Worker::spawn(ctx.clone(), None).unwrap();
            let mut library = Library::default();
            library.load(LibraryData {
                cards: vec![card()],
                modified: [10734120].into(),
                ..Default::default()
            });
            egui::CentralPanel::default().show(ctx, |ui| {
                library.show(ui, &worker);
            });
        });
        for view in 0..9 {
            egui::__run_test_ctx(|ctx| {
                apply_theme(ctx, mode);
                let mut data = sample();
                add_variant(&mut data, 1, true);
                add_variant(&mut data, 2, true);
                let mut editor = CardEditor::new(ctx, data);
                editor.voices.play(ctx, 4, vec![0.6; 96], 1.);
                editor.modal = match view {
                    0 => None,
                    1 => Some(Modal::Crop(Box::new(CropCanvas::new(&editor, 2)))),
                    2 => Some(Modal::Foil(FoilModal::new(0))),
                    4 => Some(Modal::Crop(Box::new(CropCanvas::new(&editor, 0)))),
                    5 => Some(Modal::Variants),
                    6 => Some(Modal::AskVoice(1)),
                    7 => Some(Modal::Fallback {
                        arts: vec!["100".into()],
                        cross: true,
                    }),
                    3 => Some(Modal::Rename("月亮".into())),
                    _ => Some(Modal::Discard),
                };
                egui::CentralPanel::default().show(ctx, |ui| {
                    editor.show(ui, false, atelier_core::profiles::ServerMode::Cn);
                });
                editor.modal(ctx, false);
                assert_eq!(editor.counts(), [0; 4]);
            });
        }
    }
}
#[test]
fn staging_rename_and_discard() {
    egui::__run_test_ctx(|ctx| {
        let mut editor = CardEditor::new(ctx, sample());
        editor.receive(ctx, CardOutput::Voices(vec![(4, vec![1, 2, 3])]));
        editor.receive(
            ctx,
            CardOutput::Cropped {
                images: vec![StagedImage {
                    index: 2,
                    edit: atelier_core::cards::ImageEdit {
                        png: vec![9],
                        donor_asset: None,
                    },
                    preview: egui::ColorImage::filled([2, 2], egui::Color32::BLUE),
                }],
                restored: None,
            },
        );
        editor.receive(ctx, CardOutput::Renamed("月".into()));
        assert_eq!(editor.counts(), [1, 0, 1, 0]);
        editor.back();
        assert!(matches!(editor.modal, Some(Modal::Discard)));
        editor.clear();
        assert_eq!(editor.counts(), [0; 4]);
        assert_eq!(editor.data.card.name, "月");
        assert!(editor.textures[&2].pending.is_none());
    });
}
#[test]
fn rename_validation() {
    for bad in [
        " ",
        "『",
        "』",
        "x<",
        "x>",
        "\n",
        "a\u{7f}",
        &"月".repeat(61),
    ] {
        assert!(!valid_name(bad));
    }
    assert!(valid_name(&"月".repeat(60)));
}
