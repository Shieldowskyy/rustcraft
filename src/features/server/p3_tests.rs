//! Testy jednostkowe dla funkcji P3 (opcje `server.properties`, `/ban`, `/msg`, `/help <cmd>`, `/locate`).

use crate::features::net::protocol::ServerPacket;
use crate::features::player::DeathCause;
use crate::features::world::{DimensionId, WeatherType};

use super::core::{ServerCore, ServerCoreConfig, ServerOutgoing};
use super::permissions::{OpsStore, PermissionLevel};
use super::persistence::WorldPersistence;

fn make_core(config: ServerCoreConfig) -> ServerCore {
    ServerCore::new(
        config,
        OpsStore::memory(PermissionLevel::Owner),
        WorldPersistence::Memory,
    )
}

#[test]
fn p3_02_server_options_enforce_daylight_weather_rether_quests_and_death_messages() {
    let mut core = make_core(ServerCoreConfig {
        level_seed: 133742,
        do_daylight_cycle: false,
        enable_weather: false,
        enable_explosions: false,
        enable_rether: false,
        enable_quests: false,
        enable_minimap: false,
        enable_death_messages: false,
        welcome_message: "Welcome to RustCraft!\\nBe kind.".to_string(),
        ..ServerCoreConfig::default()
    });
    core.sim.weather.set_weather(WeatherType::Thunder, Some(120.0));
    let initial_time = core.time_of_day;
    core.tick(1.0);
    assert_eq!(
        core.time_of_day, initial_time,
        "do_daylight_cycle=false should freeze time_of_day"
    );
    assert_eq!(
        core.weather_type, 0,
        "enable_weather=false should force clear weather"
    );

    core.add_player(1, "Tester".to_string(), Some(0), true, (8.5, 40.0, 8.5), 0);
    assert!(core.handle_portal_ignite_request(1, 0, 8, 40, 8).is_err());
    core.drain_outgoing();

    assert!(core.handle_player_death(1, DeathCause::Void));
    let out = core.drain_outgoing();
    assert!(
        !out.iter().any(|ev| matches!(
            ev,
            ServerOutgoing::Broadcast(ServerPacket::ChatMessage { is_system: true, .. })
        )),
        "enable_death_messages=false should suppress broadcast death message"
    );
}

#[test]
fn p3_05_ban_unban_and_banlist_commands_update_store_and_kick_online_target() {
    let mut core = make_core(ServerCoreConfig::default());
    core.add_player(1, "Host".to_string(), Some(0), true, (8.5, 40.0, 8.5), 0);
    core.add_player(2, "Griefer".to_string(), Some(0), false, (10.5, 40.0, 8.5), 0);
    core.drain_outgoing();

    core.execute_command(Some(1), "/ban Griefer Breaking bases");
    assert!(core.bans.is_banned("griefer").is_some());
    let out = core.drain_outgoing();
    assert!(out.iter().any(|ev| matches!(
        ev,
        ServerOutgoing::Kick { player_id: 2, reason } if reason.contains("Breaking bases")
    )));

    core.execute_command(Some(1), "/banlist");
    let out = core.drain_outgoing();
    assert!(out.iter().any(|ev| matches!(
        ev,
        ServerOutgoing::ToPlayer(1, ServerPacket::ChatMessage { text, .. })
            if text.to_ascii_lowercase().contains("griefer")
    )));

    core.execute_command(Some(1), "/unban Griefer");
    assert!(core.bans.is_banned("Griefer").is_none());
}

#[test]
fn p3_06_msg_delivers_only_to_sender_and_target_with_audit_log_and_errors() {
    let mut core = make_core(ServerCoreConfig::default());
    core.add_player(1, "Alice".to_string(), Some(0), false, (0.0, 40.0, 0.0), 0);
    core.add_player(2, "Bob".to_string(), Some(0), false, (5.0, 40.0, 0.0), 0);
    core.add_player(3, "Eve".to_string(), Some(0), false, (10.0, 40.0, 0.0), 0);
    core.drain_outgoing();

    core.execute_command(Some(1), "/msg Bob secret meeting");
    let out = core.drain_outgoing();

    assert!(out.iter().any(|ev| matches!(
        ev,
        ServerOutgoing::ToPlayer(2, ServerPacket::ChatMessage { sender, text, .. })
            if sender.contains("Alice") && text == "secret meeting"
    )));
    assert!(out.iter().any(|ev| matches!(
        ev,
        ServerOutgoing::ToPlayer(1, ServerPacket::ChatMessage { sender, text, .. })
            if sender.contains("Bob") && text == "secret meeting"
    )));
    assert!(
        !out.iter().any(|ev| matches!(
            ev,
            ServerOutgoing::ToPlayer(3, _) | ServerOutgoing::Broadcast(_)
        )),
        "third player Eve must not receive private whisper"
    );
    assert!(out.iter().any(|ev| matches!(
        ev,
        ServerOutgoing::ConsoleLog(msg) if msg.contains("[WHISPER]") && msg.contains("Alice -> Bob")
    )));

    // Offline player produces a clear error.
    core.execute_command(Some(1), "/msg Ghost hello");
    let err_out = core.drain_outgoing();
    assert!(err_out.iter().any(|ev| matches!(
        ev,
        ServerOutgoing::ToPlayer(1, ServerPacket::ChatMessage { text, .. })
            if text.contains("Ghost")
    )));
}

#[test]
fn p3_07_and_p3_08_help_details_and_locate_structure_biome_with_cooldown() {
    let mut core = make_core(ServerCoreConfig {
        level_seed: 133742,
        ..ServerCoreConfig::default()
    });
    core.add_player(1, "Explorer".to_string(), Some(0), true, (0.0, 40.0, 0.0), 0);
    core.drain_outgoing();

    // /help <command> returns usage + example
    core.execute_command(Some(1), "/help locate");
    let help_out = core.drain_outgoing();
    assert!(help_out.iter().any(|ev| matches!(
        ev,
        ServerOutgoing::ToPlayer(1, ServerPacket::ChatMessage { text, .. })
            if text.contains("/locate <biome|structure>")
    )));

    // /locate structure village finds deterministic coordinates
    core.execute_command(Some(1), "/locate structure village");
    let loc_out = core.drain_outgoing();
    assert!(loc_out.iter().any(|ev| matches!(
        ev,
        ServerOutgoing::ToPlayer(1, ServerPacket::ChatMessage { text, .. })
            if text.contains("village") && text.contains("blocks away")
    )));

    // Immediate second /locate hits cooldown
    core.execute_command(Some(1), "/locate biome plains");
    let cd_out = core.drain_outgoing();
    assert!(cd_out.iter().any(|ev| matches!(
        ev,
        ServerOutgoing::ToPlayer(1, ServerPacket::ChatMessage { text, .. })
            if text.contains("wait") || text.contains("Odczekaj")
    )));

    // After cooldown expires, biome search runs and resolves across ticks
    core.sim_time += 4.0;
    core.execute_command(Some(1), "/locate biome plains");
    let mut found_biome = false;
    for _ in 0..40 {
        let out = core.drain_outgoing();
        if out.iter().any(|ev| matches!(
            ev,
            ServerOutgoing::ToPlayer(1, ServerPacket::ChatMessage { text, .. })
                if text.contains("plains") && (text.contains("blocks away") || text.contains("blokow"))
        )) {
            found_biome = true;
            break;
        }
        core.tick(0.05);
    }
    assert!(found_biome, "/locate biome plains should resolve via time-sliced job");

    // Wrong dimension structure is rejected cleanly
    core.sim_time += 4.0;
    core.players.get_mut(&1).unwrap().dimension = DimensionId::Overworld.to_u8();
    core.execute_command(Some(1), "/locate structure rether_fortress");
    let wrong_dim_out = core.drain_outgoing();
    assert!(wrong_dim_out.iter().any(|ev| matches!(
        ev,
        ServerOutgoing::ToPlayer(1, ServerPacket::ChatMessage { text, .. })
            if text.contains("rether_fortress") && text.contains("Overworld")
    )));
}

#[test]
fn locate_emits_clickable_tp_link_with_height_clearance() {
    use crate::features::world::{locate_nearest_structure, StructureKind, DEFAULT_STRUCTURE_RADIUS_CHUNKS};

    let seed = 133742;
    let mut core = make_core(ServerCoreConfig {
        level_seed: seed,
        ..ServerCoreConfig::default()
    });
    core.add_player(1, "Explorer".to_string(), Some(0), true, (0.0, 40.0, 0.0), 0);
    core.drain_outgoing();

    // 1. Overworld Castle: teleport Y must clear the 25-block-tall keep spires
    let expected_castle = locate_nearest_structure(
        DimensionId::Overworld,
        0,
        0,
        seed,
        StructureKind::Castle,
        DEFAULT_STRUCTURE_RADIUS_CHUNKS,
    )
    .expect("seed 133742 should locate a castle");
    core.execute_command(Some(1), "/locate structure castle");
    let castle_out = core.drain_outgoing();
    let tp_cmd = castle_out
        .iter()
        .find_map(|ev| match ev {
            ServerOutgoing::ToPlayer(1, ServerPacket::ChatMessage { text, .. }) => {
                let start = text.find("|/tp ")? + 1;
                let end = text[start..].find("]]")? + start;
                Some(text[start..end].to_string())
            }
            _ => None,
        })
        .expect("/locate structure castle must emit a clickable [[...|/tp ...]] link");

    let parts: Vec<i32> = tp_cmd
        .split_whitespace()
        .skip(1)
        .map(|s| s.parse::<i32>().expect("numeric tp coord"))
        .collect();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0], expected_castle.x);
    assert_eq!(parts[2], expected_castle.z);
    let castle_base_y = expected_castle.y.unwrap();
    assert!(
        parts[1] >= (castle_base_y + 28).min(124),
        "castle TP y={} must clear keep spires above base_y={}",
        parts[1],
        castle_base_y
    );

    // Clicking the generated command actually teleports the player there
    core.execute_command(Some(1), &tp_cmd);
    let p = &core.players[&1];
    assert_eq!(p.x as i32, parts[0]);
    assert_eq!(p.y as i32, parts[1]);
    assert_eq!(p.z as i32, parts[2]);

    // 2. Biome locate also emits a clickable /tp link safely above surface/ocean
    core.sim_time += 4.0;
    core.drain_outgoing();
    core.execute_command(Some(1), "/locate biome plains");
    let mut biome_tp = None;
    for _ in 0..40 {
        let out = core.drain_outgoing();
        if let Some(cmd) = out.iter().find_map(|ev| match ev {
            ServerOutgoing::ToPlayer(1, ServerPacket::ChatMessage { text, .. }) => {
                let start = text.find("|/tp ")? + 1;
                let end = text[start..].find("]]")? + start;
                Some(text[start..end].to_string())
            }
            _ => None,
        }) {
            biome_tp = Some(cmd);
            break;
        }
        core.tick(0.05);
    }
    let biome_tp = biome_tp.expect("/locate biome plains must emit a clickable /tp link");
    let b_parts: Vec<i32> = biome_tp
        .split_whitespace()
        .skip(1)
        .map(|s| s.parse::<i32>().expect("numeric biome tp coord"))
        .collect();
    assert_eq!(b_parts.len(), 3);
    assert!(b_parts[1] >= 38 && b_parts[1] <= 124);
}
