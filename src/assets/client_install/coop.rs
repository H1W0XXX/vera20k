//! External launcher co-op metadata. This is separate from the ordinary
//! skirmish catalog: an authored opponent must never become an open slot.
use super::{ClientIni, canonical, read_mode, resolve_file};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct CoopHouse {
    pub country: u8,
    pub color: u8,
    pub start: u8,
    pub allied: bool,
}

#[derive(Debug)]
pub struct ClientCoop {
    pub map: PathBuf,
    pub code: Vec<PathBuf>,
    /// Minimum and maximum participant slots, before fixed catalog houses.
    pub players: u8,
    pub max_players: u8,
    pub opponents: Vec<CoopHouse>,
    pub side_count: u8,
    pub colors: Vec<u8>,
    pub excluded_countries: Vec<u8>,
    pub excluded_colors: Vec<u8>,
    pub unit_count: Option<i32>,
    pub credits: Option<i32>,
    pub difficulty: u8,
    pub short_game: Option<bool>,
    pub crates: Option<bool>,
    pub redeploy: Option<bool>,
    pub build_off_ally: Option<bool>,
    pub tech_level: Option<i32>,
    pub multi_engineer: Option<bool>,
    pub fog_of_war: Option<bool>,
    pub ally_change_allowed: Option<bool>,
}

impl ClientCoop {
    /// The lobby can put allied computers into open player slots. These are
    /// distinct from AllyHouse and EnemyHouse, which must always be present.
    pub fn roster_size(&self, humans: usize, allies: usize) -> Result<u8, String> {
        let count = humans.saturating_add(allies);
        if humans == 0 || !(self.players as usize..=self.max_players as usize).contains(&count) {
            return Err(format!(
                "Expected {}..={} co-op slots including at least one human, got {humans} humans and {allies} allied computers",
                self.players, self.max_players
            ));
        }
        Ok(count as u8)
    }

    /// Resolve an explicit physical map, including unlisted maps for diagnostics.
    /// Only the catalog can supply the mode and its relative map code path.
    pub fn read(root: &Path, name: &str, mode: &str) -> Result<Self, String> {
        let root = canonical(root)?;
        let required = |path: &str| {
            resolve_file(&root, path)?.ok_or_else(|| format!("Missing client file: {path}"))
        };
        let defs = ClientIni::read(&required("Resources/ClientDefinitions.ini")?)?;
        let catalog = ClientIni::read(&required(
            defs.value("Settings", "MPMapsPath")
                .unwrap_or("INI/MPMaps.ini"),
        )?)?;
        let map = required(name)?;
        let (section, ext) = name.rsplit_once('.').ok_or("Missing map extension")?;
        if !ext.eq_ignore_ascii_case(defs.value("Settings", "MapFileExtension").unwrap_or("map")) {
            return Err(format!("Unexpected client map extension: {ext}"));
        }
        let section = section.replace('/', "\\");
        let key = section.as_str();
        if !catalog.enabled(key, "IsCoopMission")
            || !catalog
                .value(key, "GameModes")
                .is_some_and(|v| v.split(',').any(|s| s.trim().eq_ignore_ascii_case(mode)))
        {
            return Err(format!("{name} has no co-op mode {mode}"));
        }
        let code = read_mode(&root, &catalog, mode)?
            .ok_or_else(|| format!("Missing map code for {mode}"))?
            .map_code;
        let numbers = |field: &str| -> Result<Vec<u8>, String> {
            catalog
                .value(key, field)
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|v| v.parse().map_err(|_| format!("Invalid {field}: {v}")))
                .collect()
        };
        let number = |field: &str| {
            catalog
                .value(key, field)
                .filter(|s| *s != "-1")
                .map(|s| {
                    s.parse::<i32>()
                        .map_err(|_| format!("Invalid {field}: {s}"))
                })
                .transpose()
        };
        let players = number("MinPlayers")?.unwrap_or(1);
        if !(1..=8).contains(&players) {
            return Err(format!("Invalid co-op player count: {players}"));
        }
        let maximum = number("MaxPlayers")?.unwrap_or(players);
        if !(players..=8).contains(&maximum) {
            return Err(format!("Invalid co-op maximum: {maximum}"));
        }
        let mut opponents = Vec::new();
        for (prefix, allied) in [("AllyHouse", true), ("EnemyHouse", false)] {
            for i in 0..8 {
                let field = format!("{prefix}{i}");
                let Some(value) = catalog.value(key, &field) else {
                    continue;
                };
                let fields = value
                    .split(',')
                    .map(|f| f.trim().parse::<u8>())
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| format!("Invalid {field}: {value}"))?;
                let &[country, color, start] = fields.as_slice() else {
                    return Err(format!("Invalid {field}: {value}"));
                };
                // Keep duplicate requests. The native start table assigns the last
                // claimant and its chooser places the other house.
                if start >= 8 {
                    return Err(format!("Invalid co-op start in {field}: {value}"));
                }
                opponents.push(CoopHouse {
                    country,
                    color,
                    start,
                    allied,
                });
            }
        }
        if opponents.len() + players as usize > 8 {
            return Err("Too many co-op houses".into());
        }
        let options = resolve_file(&root, "Resources/GameOptions.ini")?
            .map(|path| ClientIni::read(&path))
            .transpose()?
            .unwrap_or_default();
        // Map.SetInfoFromMpMapsINI appends each named section in order.
        // GameLobbyBase.ChangeMap applies the mode first, then the map.
        let mode_options = catalog.value(mode, "ForcedOptions").into_iter();
        let map_options = catalog
            .value(key, "ForcedOptions")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let sections: Vec<_> = mode_options.chain(map_options).collect();
        let forced_value = |field: &str| {
            sections
                .iter()
                .rev()
                .find_map(|name| catalog.value(name, field))
        };
        let is_on = |v: &str| matches!(v.to_ascii_lowercase().as_str(), "true" | "yes" | "1");
        let checkbox = |field: &str| {
            forced_value(field)
                .or_else(|| options.value(field, "Checked"))
                .map(|v| is_on(v) != options.enabled(field, "Reversed"))
        };
        let spawn = |field: &str| options.value("ForcedSpawnIniOptions", field).map(is_on);
        let mut code: Vec<_> = code.into_iter().collect();
        let mut credits = number("Credits")?;
        let mut unit_count = number("UnitCount")?;
        let mut tech_level = None;
        let mut side_count = 10;
        let mut colors = Vec::new();
        if let Some(names) = options.value("General", "Sides") {
            side_count =
                u8::try_from(names.split(',').count()).map_err(|_| "Too many client sides")?;
        }
        for (_, value) in options.entries("MPColors") {
            let index = value
                .split(',')
                .nth(3)
                .and_then(|s| s.trim().parse::<u8>().ok())
                .filter(|n| *n < 30)
                .ok_or_else(|| format!("Invalid client color: {value}"))?;
            if !colors.contains(&index) {
                colors.push(index);
            }
        }
        // WriteMap applies checked boxes in lobby order, then dropdowns.
        // Older/minimal catalogs can omit the two control lists.
        let fields = |kind: &str, marker: &str| -> Vec<&str> {
            if let Some(names) = options.value("MultiplayerGameLobby", kind) {
                names
                    .split(',')
                    .map(str::trim)
                    .filter(|field| !field.is_empty())
                    .collect()
            } else {
                options
                    .0
                    .keys()
                    .map(String::as_str)
                    .filter(|field| options.value(field, marker).is_some())
                    .collect()
            }
        };
        let mut add_code = |path: &str| -> Result<(), String> {
            if !path.is_empty() {
                if code.len() >= 32 {
                    return Err("Too many co-op additions".into());
                }
                code.push(required(path)?);
            }
            Ok(())
        };
        for field in fields("CheckBoxes", "CustomIniPath") {
            if let Some(path) = options.value(field, "CustomIniPath")
                && checkbox(field) == Some(true)
            {
                add_code(path)?;
            }
        }
        for field in fields("DropDowns", "Items") {
            let Some(value) = forced_value(field).or_else(|| options.value(field, "DefaultIndex"))
            else {
                continue;
            };
            let Some(items) = options.value(field, "Items") else {
                continue;
            };
            let Some(write) = options.value(field, "DataWriteMode") else {
                continue;
            };
            if !matches!(write.to_ascii_lowercase().as_str(), "mapcode" | "string") || value == "-1"
            {
                continue;
            }
            let item = value
                .parse()
                .ok()
                .and_then(|i| items.split(',').nth(i))
                .map(str::trim)
                .ok_or_else(|| format!("Invalid {field} selection {value}"))?;
            if write.eq_ignore_ascii_case("mapcode") {
                add_code(item)?;
            } else {
                let dest = match options.value(field, "SpawnIniOption") {
                    Some("Credits") => &mut credits,
                    Some("UnitCount") => &mut unit_count,
                    Some("TechLevel") => &mut tech_level,
                    _ => continue,
                };
                if dest.is_none() {
                    *dest = Some(
                        item.parse()
                            .map_err(|_| format!("Invalid {field} value {item}"))?,
                    );
                }
            }
        }
        if colors.is_empty() {
            colors.extend(0..8);
        }
        let difficulty = catalog
            .value(mode, "CoopDifficultyLevel")
            .unwrap_or("1")
            .parse::<u8>()
            .map_err(|_| "Invalid co-op difficulty")?;
        if difficulty > 2 {
            return Err("Invalid co-op difficulty".into());
        }
        Ok(Self {
            map,
            code,
            players: players as u8,
            // Some clients advertise eight players while reserving two AI seats.
            max_players: (maximum as u8).min(8 - opponents.len() as u8),
            opponents,
            side_count,
            colors,
            excluded_countries: numbers("DisallowedPlayerSides")?,
            excluded_colors: numbers("DisallowedPlayerColors")?,
            unit_count,
            credits,
            difficulty,
            short_game: checkbox("chkShortGame"),
            crates: checkbox("chkCrates"),
            redeploy: checkbox("chkRedeplMCV"),
            build_off_ally: checkbox("chkBuildOffAlly"),
            multi_engineer: spawn("MultiEngineer"),
            fog_of_war: spawn("FogOfWar"),
            ally_change_allowed: spawn("AlliesAllowed").or_else(|| checkbox("chkIngameAllying")),
            tech_level,
        })
    }
}

#[cfg(all(test, tests_assets))]
mod tests {
    use super::*;
    use crate::assets::asset_manager::test_support::TestDirectory;

    #[test]
    fn client_coop_preserves_reserved_starts_and_mode_overrides() {
        let dir = TestDirectory::new("coop-catalog");
        for folder in ["Resources", "INI/Map Code", "Maps/Coop"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        let write = |path: &str, text: &str| std::fs::write(dir.path().join(path), text).unwrap();
        write(
            "Resources/ClientDefinitions.ini",
            "[Settings]\nMPMapsPath=INI\\Lists.ini\n",
        );
        write(
            "Resources/GameOptions.ini",
            "[General]\nSides=East,West\n[MPColors]\nBlue=0,0,255,3\n[cmbCredits]\nItems=2000,500\nDataWriteMode=String\nSpawnIniOption=Credits\n",
        );
        write("INI/Map Code/Hard.ini", "[General]\nTeamRetaliate=no\n");
        write("Maps/Coop/Island.map", "[Basic]\n");
        let catalog = "[Hard]\nCoopDifficultyLevel=0\nCustomIniPath=INI\\Hard.ini\nForcedOptions=Defaults\n[Defaults]\nchkShortGame=yes\ncmbCredits=1\n[Settings]\nchkShortGame=no\n[Maps\\Coop\\Island]\nGameModes=Hard\nIsCoopMission=true\nMinPlayers=2\nUnitCount=0\nDisallowedPlayerSides=0,2,\nForcedOptions=Settings\nAllyHouse0=4,7,2\nEnemyHouse0=3,1,3\n";
        write("INI/Lists.ini", catalog);
        let read = || ClientCoop::read(dir.path(), "Maps/Coop/Island.map", "Hard");
        let setup = read().unwrap();
        assert_eq!(setup.players, 2);
        assert_eq!(setup.max_players, 2);
        assert_eq!(setup.roster_size(1, 1).unwrap(), 2);
        assert!(setup.roster_size(0, 2).is_err());
        assert!(setup.roster_size(1, 0).is_err());
        assert!(setup.roster_size(usize::MAX, 2).is_err());
        for maximum in [1, 9] {
            write("INI/Lists.ini", &format!("{catalog}MaxPlayers={maximum}\n"));
            assert!(read().is_err());
        }
        write("INI/Lists.ini", &format!("{catalog}MaxPlayers=8\n"));
        let expanded = read().unwrap();
        assert_eq!(expanded.roster_size(6, 0).unwrap(), 6);
        assert_eq!(expanded.roster_size(3, 3).unwrap(), 6);
        assert!(expanded.roster_size(7, 0).is_err());
        write("INI/Lists.ini", catalog);
        assert_eq!(setup.side_count, 2);
        assert_eq!(setup.colors, [3]);
        assert_eq!(setup.short_game, Some(false));
        assert_eq!(setup.credits, Some(500));
        assert_eq!(setup.unit_count, Some(0));
        assert_eq!(setup.excluded_countries, [0, 2]);
        assert_eq!(setup.difficulty, 0);
        assert!(setup.opponents[0].allied);
        assert_eq!(setup.opponents[1].start, 3);
        assert!(setup.code[0].ends_with("INI/Map Code/Hard.ini"));
        assert!(ClientCoop::read(dir.path(), "../Island.map", "Hard").is_err());
        assert!(ClientCoop::read(dir.path(), "Maps/Coop/Island.map", "Other").is_err());
        std::fs::write(
            dir.path().join("INI/Lists.ini"),
            catalog.replace("3,1,3", "3,1,2"),
        )
        .unwrap();
        assert_eq!(read().unwrap().opponents[1].start, 2);
        std::fs::write(
            dir.path().join("INI/Lists.ini"),
            catalog.replace("3,1,3", "3,1,8"),
        )
        .unwrap();
        assert!(read().is_err());
    }

    #[test]
    fn client_coop_combines_map_sections_and_lobby_defaults_in_client_order() {
        let dir = TestDirectory::new("coop-options");
        for folder in ["Resources", "INI/Map Code", "Maps"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        let write = |path: &str, text: &str| std::fs::write(dir.path().join(path), text).unwrap();
        write("Resources/ClientDefinitions.ini", "[Settings]\n");
        write("Maps/Test.map", "[Basic]\n");
        for file in [
            "INI/Map Code/Hard.ini",
            "spy.ini",
            "off.ini",
            "bonus.ini",
            "normal.ini",
        ] {
            write(file, "[General]\n");
        }
        write(
            "Resources/GameOptions.ini",
            "\
[MultiplayerGameLobby]
CheckBoxes=chkSpy,chkBonus,chkReverse,chkIngameAllying,chkBuildOffAlly
DropDowns=cmbWeapons,cmbOre,cmbTech
[ForcedSpawnIniOptions]
MultiEngineer=yes
FogOfWar=No
[chkUnused]
Checked=yes
CustomIniPath=missing.ini
[chkBonus]
Checked=no
CustomIniPath=bonus.ini
[chkSpy]
Checked=True
CustomIniPath=spy.ini
[chkReverse]
Reversed=yes
Checked=True
CustomIniPath=missing.ini
[cmbOre]
Items=normal.ini
DataWriteMode=MapCode
DefaultIndex=0
[cmbWeapons]
Items=missing.ini,off.ini
DataWriteMode=MapCode
DefaultIndex=0
[cmbTech]
Items=10,8
DataWriteMode=String
SpawnIniOption=TechLevel
DefaultIndex=1
",
        );
        let catalog = "\
[Hard]
ForcedOptions=Defaults
[Defaults]
chkIngameAllying=false
chkBuildOffAlly=true
cmbWeapons=0
[Maps\\Test]
GameModes=Hard
IsCoopMission=true
ForcedOptions=NoSW, Other
[NoSW]
cmbWeapons=1
chkBuildOffAlly=true
[Other]
chkBonus=yes
chkBuildOffAlly=false
";
        write("INI/MPMaps.ini", catalog);
        let read = || ClientCoop::read(dir.path(), "Maps/Test.map", "Hard");
        let setup = read().unwrap();
        assert_eq!(
            setup
                .code
                .iter()
                .map(|path| path.file_name().unwrap().to_str().unwrap())
                .collect::<Vec<_>>(),
            ["Hard.ini", "spy.ini", "bonus.ini", "off.ini", "normal.ini"]
        );
        assert_eq!(setup.build_off_ally, Some(false));
        assert_eq!(setup.ally_change_allowed, Some(false));
        assert_eq!(setup.multi_engineer, Some(true));
        assert_eq!(setup.fog_of_war, Some(false));
        assert_eq!(setup.tech_level, Some(8));
        write(
            "INI/MPMaps.ini",
            &catalog.replace("chkBonus=yes", "chkSpy=no"),
        );
        assert_eq!(read().unwrap().code.len(), 3);
        write(
            "INI/MPMaps.ini",
            &catalog.replace("cmbWeapons=1", "cmbWeapons=99"),
        );
        assert!(read().is_err());
    }
}
