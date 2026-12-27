//! Summarize the scores first, then show each difference once across the inputs.
use std::collections::BTreeMap;
use std::io::{self, Write};

use ripbi_app::similarity::{Comparison, Pair};

use crate::{render::plural, scan::report_name, style::Palette};

pub(super) fn write(out: &mut dyn Write, result: &Comparison, ink: &Palette) -> io::Result<()> {
    let labels = model_labels(result);
    let models: Vec<_> = result
        .models
        .iter()
        .zip(&labels)
        .filter(|(m, _)| m.error.is_none())
        .collect();
    let width = models
        .iter()
        .map(|(_, label)| label.chars().count())
        .max()
        .unwrap_or(0);
    let heading = ink.bold("Model similarity");
    match result.pairs.as_slice() {
        [] => writeln!(out, "{heading}  Need at least two readable models.")?,
        [pair] => match pair.score {
            Some(score) => writeln!(
                out,
                "{heading}  {}  ·  {}/{} distinct {} shared",
                ink.bold(&format!("{:.1}%", score * 100.0)),
                pair.matched.len(),
                pair.union,
                plural(pair.union, "formula")
            )?,
            None => writeln!(
                out,
                "{heading}  No score — neither model has a comparable formula."
            )?,
        },
        pairs => writeln!(
            out,
            "{heading}  {} models · {} pairs",
            models.len(),
            pairs.len()
        )?,
    }
    if !models.is_empty() {
        writeln!(out)?;
    }
    for (model, label) in &models {
        let n = model.groups.len();
        let size = format!(
            "{} {} · {} {} · {n} distinct {}",
            model.tables,
            plural(model.tables, "table"),
            model.measures,
            plural(model.measures, "measure"),
            plural(n, "formula")
        );
        writeln!(out, "  {label:width$}  {}", ink.muted(&size))?;
    }
    if result.pairs.len() > 1 {
        ranking(out, &result.pairs, &labels, ink)?;
    }
    if result.pairs.is_empty() || result.expressions.is_empty() {
        return Ok(());
    }

    if let [(first, _), rest @ ..] = models.as_slice()
        && rest.iter().all(|(m, _)| m.groups == first.groups)
    {
        writeln!(out, "\nAll compared measure names and formulas match.")?;
    } else {
        differences(out, result, &labels, models.len(), width, ink)?;
    }
    if result.pairs.iter().any(|pair| !pair.matched.is_empty()) {
        writeln!(
            out,
            "\n{}",
            ink.muted(
                "Check data and security before consolidating. Trace report usage with ripbi deps."
            )
        )?;
    }
    Ok(())
}

// Use the short display names from inventory unless they collide, as
// when comparing two checkouts of the same project.
fn model_labels(result: &Comparison) -> Vec<String> {
    let mut counts = BTreeMap::new();
    for model in &result.models {
        *counts.entry(model.path.file_name()).or_insert(0) += 1;
    }
    result
        .models
        .iter()
        .map(|model| {
            let path = &model.path;
            let label = if counts[&path.file_name()] > 1 {
                path.display().to_string()
            } else {
                report_name(path)
            };
            label.replace(char::is_control, " ")
        })
        .collect()
}

fn ranking(
    out: &mut dyn Write,
    pairs: &[Pair],
    labels: &[String],
    ink: &Palette,
) -> io::Result<()> {
    writeln!(
        out,
        "\n{}  {}",
        ink.bold("Formula overlap"),
        ink.muted("shared / distinct formulas")
    )?;
    let mut ranked: Vec<_> = pairs.iter().collect();
    // Stable sort preserves input order for ties. Empty unions have no score.
    ranked.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let width = pairs
        .iter()
        .map(|pair| pair.union)
        .max()
        .unwrap_or(0)
        .to_string()
        .len();
    for pair in ranked {
        let score = pair.score.map_or_else(
            || "     —".into(),
            |score| format!("{:>5.1}%", score * 100.0),
        );
        writeln!(
            out,
            "  {}  {:>width$}/{:<width$}  {} ↔ {}",
            ink.bold(&score),
            pair.matched.len(),
            pair.union,
            labels[pair.left],
            labels[pair.right]
        )?;
    }
    Ok(())
}

fn differences(
    out: &mut dyn Write,
    result: &Comparison,
    labels: &[String],
    count: usize,
    width: usize,
    ink: &Palette,
) -> io::Result<()> {
    // Look up a measure in both directions. Equal scores can hide a formula
    // swap, and two names on one formula need not be a one-to-one rename.
    let mut by_name = BTreeMap::<&str, BTreeMap<usize, Vec<&str>>>::new();
    let mut by_formula = vec![Vec::new(); result.expressions.len()];
    for (model, label) in result.models.iter().zip(labels) {
        for (&id, names) in &model.groups {
            by_formula[id].push((label.as_str(), names));
            for name in names {
                by_name
                    .entry(name)
                    .or_default()
                    .entry(id)
                    .or_default()
                    .push(label);
            }
        }
    }
    by_name.retain(|_, formulas| formulas.len() > 1);
    let mut aliases = Vec::new();
    let mut unique = BTreeMap::<Vec<&str>, Vec<String>>::new();
    for owners in by_formula {
        let Some((_, names)) = owners.first() else {
            continue;
        };
        if owners.iter().any(|(_, other)| other != names) {
            aliases.push(owners);
        } else if owners.len() < count {
            // A name with different DAX is already explained by the first
            // section. Calling it unique to either model would be misleading.
            let names: Vec<_> = names
                .iter()
                .map(String::as_str)
                .filter(|name| !by_name.contains_key(name))
                .collect();
            if !names.is_empty() {
                let models = owners.iter().map(|(label, _)| *label).collect();
                unique.entry(models).or_default().push(names.join(", "));
            }
        }
    }

    if !by_name.is_empty() {
        let heading = format!("Same name, different formulas ({})", by_name.len());
        writeln!(out, "\n{}", ink.bold(&heading))?;
        for (name, formulas) in by_name {
            let models = formulas
                .values()
                .map(|group| group.join(", "))
                .collect::<Vec<_>>();
            writeln!(
                out,
                "  {}  {}",
                name.replace(char::is_control, " "),
                models.join(" ↔ ")
            )?;
        }
    }
    if !aliases.is_empty() {
        let heading = format!("Same formula, different names ({})", aliases.len());
        writeln!(out, "\n{}", ink.bold(&heading))?;
        for (i, owners) in aliases.iter().enumerate() {
            if i > 0 {
                writeln!(out)?;
            }
            for (label, names) in owners {
                writeln!(
                    out,
                    "  {label:width$}  {}",
                    names.join(", ").replace(char::is_control, " ")
                )?;
            }
        }
    }
    for (models, mut groups) in unique {
        let n = groups.len();
        let heading = format!(
            "Only in {} ({n} {})",
            models.join(", "),
            plural(n, "formula")
        );
        writeln!(out, "\n{}", ink.bold(&heading))?;
        groups.sort_unstable();
        for group in groups {
            writeln!(out, "  {}", group.replace(char::is_control, " "))?;
        }
    }
    Ok(())
}
