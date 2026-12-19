//! Shared client co-op admission for the desktop game and scenario driver.
use crate::assets::client_install::coop::ClientCoop;
use crate::rules::ini_parser::IniFile;
use crate::skirmish_launch::{
    AiDifficulty, LaunchCountry, LaunchStartPosition, LaunchTeam, SkirmishLaunchSession,
    battle_session,
};
use anyhow::{Result, ensure};
use std::path::Path;

/// Resolve human countries, colours and available starts for all co-op modes.
pub fn session(
    map: &str,
    setup: &ClientCoop,
    order: Option<&str>,
) -> Result<SkirmishLaunchSession> {
    session_with_roster(map, setup, order, usize::from(setup.players), 0)
}

/// Participant slots are ordered humans, then optional allied AI. Fixed
/// catalog houses follow them and keep their authored starts and colors.
pub fn session_with_roster(
    map: &str,
    setup: &ClientCoop,
    order: Option<&str>,
    humans: usize,
    allies: usize,
) -> Result<SkirmishLaunchSession> {
    let players = setup
        .roster_size(humans, allies)
        .map_err(anyhow::Error::msg)?;
    let difficulty = match setup.difficulty {
        0 => AiDifficulty::Hard,
        1 => AiDifficulty::Normal,
        _ => AiDifficulty::Easy,
    };
    let country = |index: u8| LaunchCountry::from_country_index(u32::from(index));
    // Co-op allies may deliberately share the player's color. The catalog
    // specifies the excluded player colors separately from the AI roster.
    let mut colors = setup
        .colors
        .iter()
        .copied()
        .filter(|c| !setup.excluded_colors.contains(c));
    let countries: Vec<_> = (0..setup.side_count)
        .filter(|c| !setup.excluded_countries.contains(c))
        .collect();
    ensure!(!countries.is_empty(), "No eligible player countries");
    // Scripted house checks can depend on seat order even when the
    // catalog allows all permutations. Use the same roster for every peer.
    let countries = match order {
        Some(order) => {
            let selected = order
                .split(',')
                .map(|id| id.trim().parse::<u8>())
                .collect::<Result<Vec<_>, _>>()?;
            ensure!(
                selected.len() == usize::from(players),
                "country list requires {players} co-op seats"
            );
            for id in &selected {
                ensure!(countries.contains(id), "Country {id} unavailable on {map}");
            }
            selected
        }
        None => countries,
    };
    let mut starts = (0..8).filter(|s| !setup.opponents.iter().any(|seat| seat.start == *s));
    let pick = |i: usize| country(countries[i % countries.len()]);
    let computers: Vec<_> = (humans..usize::from(players))
        .map(pick)
        .chain(setup.opponents.iter().map(|seat| country(seat.country)))
        .map(|id| (id, difficulty))
        .collect();
    let mut session = battle_session(map, &computers);
    session.mode.override_file.clear();
    let template = session.humans.remove(0);
    for index in 0..players {
        let color = colors
            .next()
            .ok_or_else(|| anyhow::anyhow!("No eligible player color"))?;
        let start = LaunchStartPosition::Position(
            starts
                .next()
                .ok_or_else(|| anyhow::anyhow!("No free start"))?,
        );
        let i = usize::from(index);
        if i < humans {
            let mut human = template.clone();
            human.name = format!("Player{}", index + 1);
            human.raw_slot_index = Some(index);
            human.slot.country = pick(i);
            human.slot.color_index = color;
            human.slot.team = LaunchTeam::Team(0);
            human.slot.start_position = start;
            session.humans.push(human);
        } else {
            let ai = &mut session.opponents[i - humans];
            ai.raw_slot_index = index;
            ai.team = LaunchTeam::Team(0);
            ai.start_position = start;
            ai.color_index = color;
        }
    }
    for (i, (ai, seat)) in session.opponents[allies..]
        .iter_mut()
        .zip(&setup.opponents)
        .enumerate()
    {
        ai.raw_slot_index = players + i as u8;
        ai.team = LaunchTeam::Team(u8::from(!seat.allied));
        ai.start_position = LaunchStartPosition::Position(seat.start);
        ai.color_index = seat.color;
    }
    let o = &mut session.options;
    o.unit_count = setup.unit_count.unwrap_or(o.unit_count);
    o.starting_credits = setup.credits.unwrap_or(o.starting_credits);
    o.tech_level = setup.tech_level.unwrap_or(o.tech_level);
    o.short_game = setup.short_game.unwrap_or(o.short_game);
    o.crates = setup.crates.unwrap_or(o.crates);
    o.mcv_redeploy = setup.redeploy.unwrap_or(o.mcv_redeploy);
    o.build_off_ally = setup.build_off_ally.unwrap_or(o.build_off_ally);
    o.multi_engineer = setup.multi_engineer.unwrap_or(o.multi_engineer);
    o.fog_of_war = setup.fog_of_war.unwrap_or(o.fog_of_war);
    o.ally_change_allowed = setup.ally_change_allowed.unwrap_or(o.ally_change_allowed);
    Ok(session)
}

/// Read only plain INI overlays understood by both loaders.
pub fn map_code(path: &Path) -> Result<IniFile> {
    parse_map_code(&read_map_code(path)?)
}

/// Freeze the same bounded, decoded bytes for admission and scenario loading.
pub fn read_map_code(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = crate::util::content_crypt::read_bounded(path, 4 * 1024 * 1024)?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub fn parse_map_code(bytes: &[u8]) -> Result<IniFile> {
    let ini = IniFile::from_bytes(bytes)?;
    for section in ini.section_names() {
        ensure!(
            !section.to_ascii_lowercase().starts_with("replacemap")
                && !section.eq_ignore_ascii_case("GameModeIncludes"),
            "Unsupported map code section {section}"
        );
    }
    Ok(ini)
}
