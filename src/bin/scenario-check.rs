//! Exercise a selected mod's scenario bootstrap and first simulation frames.
use anyhow::{Result, ensure};
use std::path::Path;
use vera20k_core::{
    GameAssetManager,
    assets::{
        asset_manager::{MediaArchiveMode, mod_resources},
        mod_definition::ModDefinition,
    },
    headless_scenario::{self, SelectedScenario},
    sim::scenario_bootstrap::MatchLaunchDescriptor,
    skirmish_launch::{AiDifficulty, LaunchCountry},
    util::mod_package::ModFolder,
};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let [_, retail, folder, kind, map, frames] = args.as_slice() else {
        anyhow::bail!("usage: scenario-check RETAIL MOD mission|battle MAP FRAMES");
    };
    let frames: u32 = frames.parse()?;
    ensure!(frames > 0, "expected a positive frame count");
    let retail = Path::new(retail);
    let folder = ModFolder::open(Path::new(folder), None)?;
    let config = mod_resources(
        &folder,
        &ModDefinition::read(&folder).map_err(anyhow::Error::msg)?,
        &Default::default(),
    )
    .map_err(anyhow::Error::msg)?;
    let ares = config
        .effective_ares(Default::default())
        .map_err(anyhow::Error::msg)?;
    let phobos = config
        .effective_phobos(Default::default())
        .map_err(anyhow::Error::msg)?;
    eprintln!(
        "archives={:?} ini={:?} ares={ares:?} phobos={phobos:?}",
        config.archives, config.ini
    );
    let mut assets = GameAssetManager::with_mod_and_ares(
        retail,
        Some(&folder),
        MediaArchiveMode::STOCK_DIGITAL,
        ares,
        &config.archives,
    )?
    .with_resource_config(&config)?;
    assets.set_phobos_setting(phobos);
    assets.open_for_play();
    let descriptor;
    let scenario = match kind.as_str() {
        "mission" => SelectedScenario::Mission,
        "battle" => {
            let session = headless_scenario::battle_session(
                map,
                &[(LaunchCountry::Russia, AiDifficulty::Normal)],
            );
            descriptor =
                MatchLaunchDescriptor::from_resolved(session).map_err(anyhow::Error::msg)?;
            SelectedScenario::Battle(&descriptor)
        }
        _ => anyhow::bail!("unknown scenario kind {kind}"),
    };
    let mut scene = headless_scenario::load_selected(retail, map, 0x5eed, &mut assets, scenario)
        .map_err(anyhow::Error::msg)?;
    let start = scene.sim().session().tick();
    ensure!(
        scene.sim().session().current_house().is_some(),
        "no player house"
    );
    for _ in 0..frames {
        scene.tick();
    }
    let committed = scene.sim().session().tick() - start;
    let rules = &scene.runtime.resources.rules;
    println!(
        "{}",
        serde_json::json!({
            "map":map, "rules":assets.ini_roots().rules(), "ares":rules.ares(), "phobos":rules.phobos(),
            "houses":scene.sim().houses().len(), "theater":scene.map.header.theater,
            "triggers":scene.map.ini.section_or_empty("Triggers").entry_count(),
            "frames":committed,
        })
    );
    ensure!(
        committed == u64::from(frames),
        "only {committed}/{frames} frames advanced"
    );
    Ok(())
}
