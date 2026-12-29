use super::{variant_resource, voice, LoadedVariantVoicePlan, SlotDescriptor, SlotKind};
use crate::{context::MASTER, texture_io::original_path, AtelierContext, Result};
use anyhow::{ensure, Context};
use atelier_master::{
    battle_field::{fields, Coordinates, Target},
    catalog::CardEntry,
};
use std::{collections::BTreeSet, fs};

#[derive(Debug, PartialEq, Eq)]
pub struct VariantImage {
    pub source: usize,
    pub target: usize,
}

#[derive(Debug)]
pub struct VariantGroup {
    pub group: u32,
    pub images: Vec<VariantImage>,
}

/// Use the existing editor slot order. The base evolution header determines
/// whether a complete set needs the second face and header. Crests are optional.
pub fn complete_variant_groups(slots: &[SlotDescriptor]) -> Vec<VariantGroup> {
    let find = |group, state, kind| {
        slots
            .iter()
            .position(|s| s.variant == group && s.state == state && s.kind == kind)
    };
    let evolved = find(0, 1, SlotKind::Header).is_some();
    let groups: BTreeSet<_> = slots
        .iter()
        .filter(|s| s.kind == SlotKind::Face && s.variant > 0)
        .map(|s| s.variant)
        .collect();
    groups
        .into_iter()
        .filter_map(|group| {
            let mut images = Vec::new();
            for state in 0..=u8::from(evolved) {
                for kind in [SlotKind::Face, SlotKind::Header] {
                    images.push(VariantImage {
                        source: find(group, state, kind)?,
                        target: find(0, state, kind)?,
                    });
                }
            }
            for state in 0..=u8::from(evolved) {
                for kind in [SlotKind::Crest, SlotKind::Faith] {
                    let symbol = |variant| {
                        let face = &slots[find(variant, state, SlotKind::Face)?];
                        slots.iter().position(|s| {
                            s.kind == kind
                                && s.variant == variant
                                && s.state == state
                                && s.art == face.art
                        })
                    };
                    if let (Some(source), Some(target)) = (symbol(group), symbol(0)) {
                        images.push(VariantImage { source, target });
                    }
                }
            }
            Some(VariantGroup { group, images })
        })
        .collect()
}

/// Indices refer to the supplied editor slots, including any pending image previews.
/// A missing independent voice pack must not discard a valid visual replacement.
pub struct VariantReplacement {
    pub images: Vec<VariantImage>,
    pub field: Option<VariantField>,
    pub voice: Option<Result<LoadedVariantVoicePlan>>,
}

pub fn load_variant_replacement(
    ctx: &AtelierContext,
    card: &CardEntry,
    slots: &[SlotDescriptor],
    group: u32,
    sync_voice: bool,
) -> Result<VariantReplacement> {
    let selected = complete_variant_groups(slots)
        .into_iter()
        .find(|v| v.group == group)
        .context("这组异画缺少对应卡图或横幅")?;
    let field = (card.typ == 1)
        .then(|| variant_field(ctx, card, group))
        .transpose()?;
    Ok(VariantReplacement {
        images: selected.images,
        field,
        voice: sync_voice.then(|| voice::load_for_slots(ctx, card, group, slots)),
    })
}

#[derive(Debug)]
pub struct VariantField {
    /// Current base card framing, for optimistic write checks.
    pub before: Coordinates,
    /// Current variant framing to copy to the base card.
    pub after: Coordinates,
    pub default: Coordinates,
}

pub fn variant_field(ctx: &AtelierContext, card: &CardEntry, group: u32) -> Result<VariantField> {
    ensure!(card.typ == 1, "只有随从可以编辑战场取景");
    let variant = Target::Resource(variant_resource(ctx, card, group)?);
    let current = fs::read(ctx.master_path()?)?;
    let original = original_path(ctx, MASTER)?;
    let after = fields(&current, variant)?;
    Ok(VariantField {
        before: fields(&current, Target::Card(card.id))?,
        after,
        default: if original == ctx.master_path()? {
            after
        } else {
            fields(&fs::read(original)?, variant)?
        },
    })
}

#[test]
fn variant_slots_require_pairs_and_match_crests_by_art() {
    let mut slots = vec![];
    for (variant, state) in [(0, 0), (1, 0), (2, 0), (0, 1), (2, 1)] {
        for kind in [SlotKind::Face, SlotKind::Header] {
            slots.push(SlotDescriptor {
                variant,
                state,
                kind,
                art: format!("{variant}{state}"),
                label: String::new(),
                asset: String::new(),
                size: None,
                has_foil: false,
                media_key: None,
                clip: None,
            });
        }
    }
    assert_eq!(complete_variant_groups(&slots[..6]).len(), 2);
    let icon = |variant, kind| SlotDescriptor {
        variant,
        state: 0,
        kind,
        art: format!("{variant}0"),
        label: String::new(),
        asset: String::new(),
        size: None,
        has_foil: false,
        media_key: None,
        clip: None,
    };
    for variant in [0, 2] {
        slots.push(icon(variant, SlotKind::Crest));
    }
    let groups = complete_variant_groups(&slots);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].group, 2);
    assert_eq!(groups[0].images.len(), 5);
    assert_eq!(
        groups[0].images[4],
        VariantImage {
            source: 11,
            target: 10
        }
    );
    // A faith icon must never pair with a crest, even on the same illustration.
    for i in [10, 11] {
        slots.push(icon(slots[i].variant, SlotKind::Faith));
        let plan = complete_variant_groups(&slots);
        assert_eq!(plan[0].images.len(), if i == 10 { 5 } else { 6 });
    }
    assert_eq!(
        complete_variant_groups(&slots)[0].images[5],
        VariantImage {
            source: 13,
            target: 12
        }
    );
    slots.remove(9);
    assert!(complete_variant_groups(&slots).is_empty());
}
