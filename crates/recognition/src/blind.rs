use crate::model::BlindFilterStats;
use project_schema::{CadEntity, EntityGeometry};
use std::collections::HashSet;

/// Strip ALL room labels, text strings, leader annotations, table cell strings, and
/// `BlockReference` attributes so Pass B (`blind_mode = true`) performs genuine
/// nameless-room inference with ZERO text leakage.
pub fn apply_blind_filter(
    top_entities: &[CadEntity],
    expanded_entities: &[CadEntity],
    blind_mode: bool,
    strip_block_names: bool,
) -> (Vec<CadEntity>, Vec<CadEntity>, BlindFilterStats) {
    if !blind_mode {
        return (
            top_entities.to_vec(),
            expanded_entities.to_vec(),
            BlindFilterStats::default(),
        );
    }

    let mut stats = BlindFilterStats {
        blind_mode_active: true,
        block_names_stripped: strip_block_names,
        ..Default::default()
    };

    let mut seen_text = HashSet::<String>::new();
    let mut seen_leader = HashSet::<String>::new();
    let mut seen_attr = HashSet::<String>::new();
    let mut seen_table = HashSet::<String>::new();

    let mut scrub = |src: &[CadEntity], stats: &mut BlindFilterStats| -> Vec<CadEntity> {
        let mut out = Vec::with_capacity(src.len());
        for ent in src {
            let mut e = ent.clone();
            let uniq = format!(
                "{}|{}",
                e.handle,
                e.source_entity_handle.as_deref().unwrap_or("")
            );
            if strip_block_names {
                if e.parent_block_name.is_some() {
                    e.parent_block_name = Some("ANON_BLK".into());
                }
                for n in &mut e.block_name_path {
                    *n = "ANON_BLK".into();
                }
            }
            match &mut e.geometry {
                EntityGeometry::Text {
                    content,
                    plain_text,
                    ..
                } => {
                    if (!content.is_empty() || plain_text.is_some()) && seen_text.insert(uniq) {
                        stats.stripped_text_entities += 1;
                    }
                    content.clear();
                    *plain_text = None;
                    // Completely drop standalone text entities from blinded geometric input
                    continue;
                }
                EntityGeometry::Leader {
                    annotation_text,
                    plain_text,
                    ..
                } => {
                    if (annotation_text.is_some() || plain_text.is_some())
                        && seen_leader.insert(uniq)
                    {
                        stats.stripped_leader_texts += 1;
                    }
                    *annotation_text = None;
                    *plain_text = None;
                }
                EntityGeometry::MLeader {
                    text, plain_text, ..
                } => {
                    if (!text.is_empty() || plain_text.is_some()) && seen_leader.insert(uniq) {
                        stats.stripped_leader_texts += 1;
                    }
                    text.clear();
                    *plain_text = None;
                    continue;
                }
                EntityGeometry::Table { cells, .. } => {
                    let count_this = seen_table.insert(uniq);
                    for row in cells.iter_mut() {
                        for c in row.iter_mut() {
                            if !c.is_empty() && count_this {
                                stats.stripped_table_cells += 1;
                            }
                            c.clear();
                        }
                    }
                }
                EntityGeometry::BlockReference {
                    block_name,
                    attributes,
                    ..
                } => {
                    if !attributes.is_empty() {
                        if seen_attr.insert(uniq) {
                            stats.stripped_block_attributes += attributes.len();
                        }
                        attributes.clear();
                    }
                    if strip_block_names {
                        *block_name = "ANON_BLK".into();
                    }
                }
                EntityGeometry::Dimension { text_override, .. } => {
                    *text_override = None;
                }
                _ => {}
            }
            out.push(e);
        }
        out
    };

    let b_top = scrub(top_entities, &mut stats);
    let b_exp = scrub(expanded_entities, &mut stats);
    (b_top, b_exp, stats)
}
