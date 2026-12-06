//! Usage: cargo run -p d2r-data --example d2data_audit -- <d2data checkout>/json [data dir] [--enrich]
//!        [--rolls <D2R strings/skills.json>]
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let enrich = args.iter().any(|a| a == "--enrich");
    let rolls = args.iter().position(|a| a == "--rolls").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    let mut paths = args
        .iter()
        .enumerate()
        .filter(|(i, a)| !a.starts_with("--") && !(*i > 0 && args[i - 1] == "--rolls"))
        .map(|(_, a)| PathBuf::from(a));
    let Some(json) = paths.next() else {
        eprintln!("usage: d2data_audit <d2data>/json [data dir] [--enrich] [--rolls <strings/skills.json>]");
        std::process::exit(2);
    };
    let data = paths
        .next()
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data"));
    if enrich {
        match d2r_data::d2data_audit::enrich(&json, &data) {
            Ok((text, done)) => {
                std::fs::write(data.join("game_dictionary.json"), text).expect("write game_dictionary.json");
                eprintln!(
                    "기술 계열 {}개 · 단일 기술 {}개 추가, 단일 기술 문구 {}개 정리",
                    done.skill_tabs, done.single_skills, done.templates_fixed
                );
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }
    if let Some(strings) = rolls {
        match d2r_data::item_rolls::write_into_dictionary(&json, &strings, &data) {
            Ok((text, r)) => {
                std::fs::write(data.join("game_dictionary.json"), text).expect("write game_dictionary.json");
                eprintln!(
                    "롤 표: 기술 {}개 · 스태프 모드 계열 {}개 · 자동 접사 베이스 {}개 · 접사 {}개",
                    r.skills.len(),
                    r.staffmods.len(),
                    r.auto_groups.len(),
                    r.affixes.len()
                );
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2);
            }
        }
    }
    match d2r_data::d2data_audit::audit(&json, &data) {
        Ok(findings) => {
            for f in &findings {
                println!("{f}");
            }
            eprintln!("차이 {}건", findings.len());
            if !findings.is_empty() {
                std::process::exit(1);
            }
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    }
}
