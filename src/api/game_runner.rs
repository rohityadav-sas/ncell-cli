use crate::error::{Error, Result};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

const SPAWN_X: i32 = 64_000;
const TICK_RATE: u32 = 60;
const SEGMENT_TICKS: u32 = 600;
const TOTAL_SEGMENTS: u32 = 12;

const PLAYER_X: i32 = 7_600;
const PLAYER_W: i32 = 3_200;
const PLAYER_H: i32 = 4_200;
const JUMP_VY: i32 = 1_260;
const GRAVITY: i32 = 84;

const MAX_LIVES: u8 = 2;
const HIT_INVULN_TICKS: u32 = 60;
const MAX_JUMPS_PER_SEGMENT: usize = 25;

const ITEM_COIN: u8 = 0;
const ITEM_BONUS_ORB: u8 = 1;
const ITEM_EXTRA_LIFE: u8 = 2;

const AIR_STATES: usize = 31;
const BEAM_WIDTH: usize = 32;

pub(crate) const DEFAULT_RUNNER_COST: u64 = 15;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Obstacle {
    spawn_tick: u32,
    x: i32,
    w: i32,
    h: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Collectible {
    item_type: u8,
    spawn_tick: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    taken: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SimResult {
    valid: bool,
    crashed: bool,
    end_tick: u32,
    coins_collected: u32,
    bonus_collected: u32,
    life_collected: u32,
    carry_h: i32,
    carry_vy: i32,
    carry_lives: u8,
    carry_invuln: u32,
}

impl super::check_in::GameSession {
    /// Play one full Ncell Runner sprint (`api/runner_play.php`), stepping through
    /// fog-of-war segments and reporting each synced segment and wait interval.
    pub fn runner(
        &mut self,
        mut on_segment: impl FnMut(&Value),
        mut on_wait: impl FnMut(u32, u32, Duration) -> Result<()>,
    ) -> Result<Value> {
        super::check_in::require_csrf(&self.csrf)?;
        play(
            self,
            &super::game_endpoint("api/runner_play.php"),
            &mut on_segment,
            &mut on_wait,
        )
    }
}

fn play(
    session: &mut super::check_in::GameSession,
    endpoint: &str,
    on_segment: &mut impl FnMut(&Value),
    on_wait: &mut impl FnMut(u32, u32, Duration) -> Result<()>,
) -> Result<Value> {
    let start = request(session, endpoint, &[("action", "start")])?;
    if let Some(tokens) = start["stats"]["game_tokens"].as_u64() {
        session.tokens = Some(tokens);
    }
    if let Some(cost) = start["cost"].as_u64() {
        session.costs.insert("runner".to_owned(), cost);
    }

    let round_token = start["round_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Error::InvalidResponse)?
        .to_owned();
    let mut checkpoint_token = start["checkpoint_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(Error::InvalidResponse)?
        .to_owned();
    let mut seg_index = start["seg_index"].as_u64().unwrap_or(0) as u32;
    let mut seg_seed = start["seg_seed"].as_u64().ok_or(Error::InvalidResponse)? as u32;

    let tick_rate = positive_config_u32(&start["config"]["tick_rate"], TICK_RATE);
    let segment_ticks = positive_config_u32(&start["config"]["segment_ticks"], SEGMENT_TICKS);
    let total_segments = positive_config_u32(&start["config"]["total_segments"], TOTAL_SEGMENTS);

    let mut carry_h = 0;
    let mut carry_vy = 0;
    let mut carry_lives = 1;
    let mut carry_invuln = 0;
    let mut telemetry = TelemetryTracker::new(seg_seed);

    loop {
        let jumps = plan_segment_jumps(
            seg_index,
            seg_seed,
            segment_ticks,
            carry_h,
            carry_vy,
            carry_lives,
            carry_invuln,
        );
        let sim = simulate_segment(
            seg_index,
            seg_seed,
            segment_ticks,
            &jumps,
            carry_h,
            carry_vy,
            carry_lives,
            carry_invuln,
        );
        if !sim.valid {
            return Err(Error::InvalidResponse);
        }

        telemetry.record_jumps(jumps.len(), seg_seed);
        let seg_start = seg_index.saturating_mul(segment_ticks);
        let elapsed_ticks = sim.end_tick.saturating_sub(seg_start);
        let wait = Duration::from_secs_f64(elapsed_ticks as f64 / f64::from(tick_rate));
        if !wait.is_zero() {
            on_wait(seg_index + 1, total_segments, wait)?;
        }

        let seg_str = seg_index.to_string();
        let jumps_json = serde_json::to_string(&jumps).map_err(|_| Error::InvalidResponse)?;
        let telemetry_json = telemetry.snapshot_json();
        let is_final = sim.crashed || seg_index + 1 >= total_segments;

        if !is_final {
            let res = request(
                session,
                endpoint,
                &[
                    ("action", "checkpoint"),
                    ("round_token", &round_token),
                    ("checkpoint_token", &checkpoint_token),
                    ("seg_index", &seg_str),
                    ("jumps", &jumps_json),
                    ("telemetry", &telemetry_json),
                ],
            )?;
            let lives = res["lives"].as_u64().unwrap_or(u64::from(sim.carry_lives));
            on_segment(&json!({
                "zone": seg_index + 1,
                "total_zones": total_segments,
                "ticks": sim.end_tick,
                "jumps": jumps.len(),
                "coins": sim.coins_collected,
                "bonus": sim.bonus_collected,
                "lives": lives,
                "response": res,
            }));
            if res["crashed"] == true {
                if let Some(tokens) = res["stats"]["game_tokens"].as_u64() {
                    session.tokens = Some(tokens);
                }
                return Ok(res);
            }
            checkpoint_token = res["checkpoint_token"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(Error::InvalidResponse)?
                .to_owned();
            seg_index = res["next_seg_index"]
                .as_u64()
                .ok_or(Error::InvalidResponse)? as u32;
            seg_seed = res["seg_seed"].as_u64().ok_or(Error::InvalidResponse)? as u32;
            carry_h = sim.carry_h;
            carry_vy = sim.carry_vy;
            carry_lives = (lives as u8).clamp(1, MAX_LIVES);
            carry_invuln = sim.carry_invuln;
        } else {
            let end_tick_str = sim.end_tick.to_string();
            let res = request(
                session,
                endpoint,
                &[
                    ("action", "finish"),
                    ("round_token", &round_token),
                    ("checkpoint_token", &checkpoint_token),
                    ("seg_index", &seg_str),
                    ("end_tick", &end_tick_str),
                    ("jumps", &jumps_json),
                    ("telemetry", &telemetry_json),
                ],
            )?;
            on_segment(&json!({
                "zone": seg_index + 1,
                "total_zones": total_segments,
                "ticks": sim.end_tick,
                "jumps": jumps.len(),
                "coins": sim.coins_collected,
                "bonus": sim.bonus_collected,
                "lives": sim.carry_lives,
                "response": res,
            }));
            if let Some(tokens) = res["stats"]["game_tokens"].as_u64() {
                session.tokens = Some(tokens);
            }
            return Ok(res);
        }
    }
}

fn positive_config_u32(value: &Value, default: u32) -> u32 {
    value
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0)
        .unwrap_or(default)
}

fn request(
    session: &super::check_in::GameSession,
    endpoint: &str,
    fields: &[(&str, &str)],
) -> Result<Value> {
    let (status, data) = session.api_post(endpoint, fields, "Runner game website")?;
    if !(200..300).contains(&status) || data["success"] != true || !data["error"].is_null() {
        return Err(Error::CheckIn {
            message: super::check_in::clean_message(
                data["error"]
                    .as_str()
                    .or_else(|| data["message"].as_str())
                    .unwrap_or("Runner game request failed"),
            ),
            status,
            response: Box::new(data),
        });
    }
    Ok(data)
}

fn next_u32(state: u32) -> u32 {
    let mut x = if state == 0 { 0x9E37_79B9 } else { state };
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    x
}

fn rand_range(state: u32, min: u32, max: u32) -> (u32, u32) {
    let next = next_u32(state);
    let span = (max - min) + 1;
    (next, min + (next % span))
}

fn speed_at_tick(t: u32) -> i32 {
    (740 + (t / 7) as i32).min(1_600)
}

fn generate_segment_entities(
    seg_index: u32,
    seg_seed: u32,
    segment_ticks: u32,
) -> (Vec<Obstacle>, Vec<Collectible>) {
    let mut rng = if seg_seed == 0 { 0x9E37_79B9 } else { seg_seed };
    let seg_start = seg_index * segment_ticks;
    let mut obstacles = Vec::new();
    let mut coins = Vec::new();

    let min_gap = 35_u32.max(58_u32.saturating_sub(seg_index * 2));
    let max_gap = 48_u32.max(78_u32.saturating_sub(seg_index * 3));

    let mut cursor = 26_u32;
    while cursor <= 478 {
        let jitter;
        (rng, jitter) = rand_range(rng, 0, 8);
        let spawn_local = cursor + jitter;
        if spawn_local > 485 {
            break;
        }

        let max_kind = if seg_index >= 1 { 3 } else { 2 };
        let kind;
        (rng, kind) = rand_range(rng, 0, max_kind);
        let (w, h) = match kind {
            0 => (3_000, 5_100),
            1 => (2_700, 5_500),
            2 => (4_200, 3_600),
            _ => (4_800, 3_900),
        };

        obstacles.push(Obstacle {
            spawn_tick: seg_start + spawn_local,
            x: SPAWN_X,
            w,
            h,
        });

        let gap;
        (rng, gap) = rand_range(rng, min_gap, max_gap);
        cursor = spawn_local + gap;
    }

    let obs_count = obstacles.len();
    for c in 0..5 {
        let (coin_spawn, coin_y) = if c < obs_count {
            let target_obs = &obstacles[c];
            let h_bonus;
            (rng, h_bonus) = rand_range(rng, 2_200, 3_200);
            (target_obs.spawn_tick, target_obs.h + h_bonus as i32)
        } else {
            let last_spawn = obstacles
                .last()
                .map_or(seg_start + 180, |obs| obs.spawn_tick);
            let offset = 24 + ((c - obs_count) as u32 * 18);
            let is_high;
            (rng, is_high) = rand_range(rng, 0, 1);
            (
                (seg_start + 485).min(last_spawn + offset),
                if is_high == 1 { 6_600 } else { 1_800 },
            )
        };

        coins.push(Collectible {
            item_type: ITEM_COIN,
            spawn_tick: coin_spawn,
            x: SPAWN_X,
            y: coin_y,
            w: 2_400,
            h: 2_400,
            taken: false,
        });
    }

    if seg_index % 2 == 1 {
        let (_, orb_offset) = rand_range(rng, 16, 26);
        let orb_anchor = if obs_count >= 2 {
            obstacles[1].spawn_tick
        } else {
            seg_start + 220
        };
        coins.push(Collectible {
            item_type: ITEM_BONUS_ORB,
            spawn_tick: (seg_start + 480).min(orb_anchor + orb_offset),
            x: SPAWN_X,
            y: 7_800,
            w: 2_600,
            h: 2_600,
            taken: false,
        });
    }

    if seg_index == 5 {
        let life_anchor = obstacles
            .last()
            .map_or(seg_start + 310, |obs| obs.spawn_tick);
        coins.push(Collectible {
            item_type: ITEM_EXTRA_LIFE,
            spawn_tick: (seg_start + 486).min(life_anchor + 20),
            x: SPAWN_X,
            y: 7_000,
            w: 2_600,
            h: 2_600,
            taken: false,
        });
    }

    (obstacles, coins)
}

#[allow(clippy::too_many_arguments)]
fn simulate_segment(
    seg_index: u32,
    seg_seed: u32,
    segment_ticks: u32,
    jumps: &[u32],
    start_h: i32,
    start_vy: i32,
    start_lives: u8,
    start_invuln: u32,
) -> SimResult {
    let seg_start = seg_index * segment_ticks;
    let limit = seg_start + segment_ticks;

    if jumps.len() > MAX_JUMPS_PER_SEGMENT {
        return invalid_sim(seg_start, start_lives);
    }
    let mut prev: Option<u32> = None;
    for &jt in jumps {
        if jt < seg_start || jt >= limit || prev.is_some_and(|p| jt <= p) {
            return invalid_sim(seg_start, start_lives);
        }
        prev = Some(jt);
    }

    let (mut obstacles, mut coins) = generate_segment_entities(seg_index, seg_seed, segment_ticks);
    let mut h = start_h;
    let mut vy = start_vy;
    let mut lives = start_lives.clamp(1, MAX_LIVES);
    let mut invuln = start_invuln;
    let mut coins_collected = 0;
    let mut bonus_collected = 0;
    let mut life_collected = 0;
    let mut jump_cursor = 0;

    for t in seg_start..limit {
        let speed = speed_at_tick(t);
        invuln = invuln.saturating_sub(1);

        let want_jump = jumps.get(jump_cursor) == Some(&t);
        if want_jump {
            jump_cursor += 1;
            if h != 0 {
                return SimResult {
                    valid: false,
                    crashed: true,
                    end_tick: t,
                    coins_collected,
                    bonus_collected,
                    life_collected,
                    carry_h: h,
                    carry_vy: vy,
                    carry_lives: lives,
                    carry_invuln: invuln,
                };
            }
            vy = JUMP_VY;
        }

        if h > 0 || vy > 0 {
            h += vy;
            vy -= GRAVITY;
            if h <= 0 {
                h = 0;
                vy = 0;
            }
        }

        let p_left = PLAYER_X + 400;
        let p_right = PLAYER_X + PLAYER_W - 400;
        let p_bottom = h + 150;
        let p_top = h + PLAYER_H - 300;

        for item in &mut coins {
            if t < item.spawn_tick || item.taken {
                continue;
            }
            item.x -= speed;
            let c_left = item.x - 500;
            let c_right = item.x + item.w + 500;
            let c_bottom = item.y - 500;
            let c_top = item.y + item.h + 500;
            if p_right > c_left && p_left < c_right && p_top > c_bottom && p_bottom < c_top {
                item.taken = true;
                match item.item_type {
                    ITEM_BONUS_ORB => bonus_collected += 1,
                    ITEM_EXTRA_LIFE => {
                        if lives < MAX_LIVES {
                            lives += 1;
                            life_collected += 1;
                        } else {
                            bonus_collected += 1;
                        }
                    }
                    _ => coins_collected += 1,
                }
            }
        }

        for obs in &mut obstacles {
            if t < obs.spawn_tick {
                continue;
            }
            obs.x -= speed;
            if invuln > 0 {
                continue;
            }
            let o_left = obs.x + 200;
            let o_right = obs.x + obs.w - 200;
            let o_top = obs.h - 200;
            if p_right > o_left && p_left < o_right && p_bottom < o_top && p_top > 0 {
                if lives > 1 {
                    lives -= 1;
                    invuln = HIT_INVULN_TICKS;
                    continue;
                }
                return SimResult {
                    valid: true,
                    crashed: true,
                    end_tick: t,
                    coins_collected,
                    bonus_collected,
                    life_collected,
                    carry_h: h,
                    carry_vy: vy,
                    carry_lives: 0,
                    carry_invuln: 0,
                };
            }
        }
    }

    SimResult {
        valid: true,
        crashed: false,
        end_tick: limit,
        coins_collected,
        bonus_collected,
        life_collected,
        carry_h: h,
        carry_vy: vy,
        carry_lives: lives,
        carry_invuln: invuln,
    }
}

fn invalid_sim(end_tick: u32, start_lives: u8) -> SimResult {
    SimResult {
        valid: false,
        crashed: true,
        end_tick,
        coins_collected: 0,
        bonus_collected: 0,
        life_collected: 0,
        carry_h: 0,
        carry_vy: 0,
        carry_lives: start_lives.max(1),
        carry_invuln: 0,
    }
}

/// Height after the tick for each airborne phase `0..=30` (`0` = grounded, `1` = jump start tick).
fn jump_heights() -> [i32; AIR_STATES] {
    let mut heights = [0; AIR_STATES];
    let mut h = 0;
    let mut vy = JUMP_VY;
    for slot in heights.iter_mut().skip(1) {
        h += vy;
        vy -= GRAVITY;
        if h <= 0 {
            h = 0;
        }
        *slot = h;
    }
    heights
}

fn item_points(item_type: u8) -> u16 {
    match item_type {
        ITEM_BONUS_ORB => 10,
        ITEM_EXTRA_LIFE => 20,
        _ => 3,
    }
}

#[derive(Clone, Copy)]
struct PlanNode {
    air: u8,
    jumps_used: u8,
    taken_mask: u32,
    score: u16,
    parent: Option<usize>,
    jumped_tick: Option<u32>,
}

/// Plan a crash-free jump sequence for one segment that maximizes collectible XP
/// and prefers ending grounded (`air == 0`) within the 25-jump segment limit.
fn plan_segment_jumps(
    seg_index: u32,
    seg_seed: u32,
    segment_ticks: u32,
    start_h: i32,
    start_vy: i32,
    _start_lives: u8,
    start_invuln: u32,
) -> Vec<u32> {
    let seg_start = seg_index * segment_ticks;
    let (mut obstacles, mut coins) = generate_segment_entities(seg_index, seg_seed, segment_ticks);
    let heights = jump_heights();

    // If a prior segment ended airborne, step through the carried arc without jumping until grounded.
    let mut pre_ticks = 0u32;
    let mut carry_h = start_h;
    let mut carry_vy = start_vy;
    let mut invuln = start_invuln;
    let mut pre_taken = 0u32;
    let mut pre_score = 0u16;
    while pre_ticks < segment_ticks && (carry_h > 0 || carry_vy > 0) {
        let t = seg_start + pre_ticks;
        let speed = speed_at_tick(t);
        invuln = invuln.saturating_sub(1);
        carry_h += carry_vy;
        carry_vy -= GRAVITY;
        if carry_h <= 0 {
            carry_h = 0;
            carry_vy = 0;
        }
        let p_left = PLAYER_X + 400;
        let p_right = PLAYER_X + PLAYER_W - 400;
        let p_bottom = carry_h + 150;
        let p_top = carry_h + PLAYER_H - 300;
        for (idx, item) in coins.iter_mut().enumerate() {
            if t >= item.spawn_tick && !item.taken {
                item.x -= speed;
                if p_right > item.x - 500
                    && p_left < item.x + item.w + 500
                    && p_top > item.y - 500
                    && p_bottom < item.y + item.h + 500
                {
                    item.taken = true;
                    if idx < 32 {
                        pre_taken |= 1 << idx;
                    }
                    pre_score = pre_score.saturating_add(item_points(item.item_type));
                }
            }
        }
        for obs in &mut obstacles {
            if t >= obs.spawn_tick {
                obs.x -= speed;
            }
        }
        pre_ticks += 1;
    }

    let remaining_ticks = segment_ticks.saturating_sub(pre_ticks) as usize;
    let mut obs_crash = vec![[false; AIR_STATES]; remaining_ticks];
    let mut item_hits = vec![[0u32; AIR_STATES]; remaining_ticks];
    let item_scores: Vec<u16> = coins.iter().map(|c| item_points(c.item_type)).collect();

    for dt in 0..remaining_ticks {
        let t = seg_start + pre_ticks + dt as u32;
        let speed = speed_at_tick(t);
        invuln = invuln.saturating_sub(1);
        for item in &mut coins {
            if t >= item.spawn_tick {
                item.x -= speed;
            }
        }
        for obs in &mut obstacles {
            if t >= obs.spawn_tick {
                obs.x -= speed;
            }
        }
        let p_left = PLAYER_X + 400;
        let p_right = PLAYER_X + PLAYER_W - 400;
        for (air, &h) in heights.iter().enumerate() {
            let p_bottom = h + 150;
            let p_top = h + PLAYER_H - 300;
            if invuln == 0
                && obstacles.iter().any(|obs| {
                    t >= obs.spawn_tick
                        && p_right > obs.x + 200
                        && p_left < obs.x + obs.w - 200
                        && p_bottom < obs.h - 200
                        && p_top > 0
                })
            {
                obs_crash[dt][air] = true;
            }
            let mut mask = 0u32;
            for (idx, item) in coins.iter().enumerate() {
                if idx < 32
                    && t >= item.spawn_tick
                    && p_right > item.x - 500
                    && p_left < item.x + item.w + 500
                    && p_top > item.y - 500
                    && p_bottom < item.y + item.h + 500
                {
                    mask |= 1 << idx;
                }
            }
            item_hits[dt][air] = mask;
        }
    }

    let mut arena = vec![PlanNode {
        air: 0,
        jumps_used: 0,
        taken_mask: pre_taken,
        score: pre_score,
        parent: None,
        jumped_tick: None,
    }];
    let mut beam = vec![0usize];
    let mut best_fallback = 0usize;

    for dt in 0..remaining_ticks {
        let t = seg_start + pre_ticks + dt as u32;
        let mut dedup: HashMap<(u8, u32), usize> = HashMap::new();
        let mut candidates = Vec::new();

        for &node_idx in &beam {
            let node = arena[node_idx];
            if node.air == 0 {
                candidates.push((node_idx, 0u8, node.jumps_used, None));
                if usize::from(node.jumps_used) < MAX_JUMPS_PER_SEGMENT {
                    candidates.push((node_idx, 1u8, node.jumps_used + 1, Some(t)));
                }
            } else {
                let next_air = if usize::from(node.air) + 1 >= AIR_STATES {
                    0
                } else {
                    node.air + 1
                };
                candidates.push((node_idx, next_air, node.jumps_used, None));
            }
        }

        for (parent_idx, next_air, jumps_used, jumped_tick) in candidates {
            if obs_crash[dt][usize::from(next_air)] {
                continue;
            }
            let parent = arena[parent_idx];
            let hits = item_hits[dt][usize::from(next_air)] & !parent.taken_mask;
            let mut added = 0u16;
            if hits != 0 {
                for (idx, &pts) in item_scores.iter().enumerate() {
                    if idx < 32 && (hits & (1 << idx)) != 0 {
                        added = added.saturating_add(pts);
                    }
                }
            }
            let taken_mask = parent.taken_mask | hits;
            let score = parent.score.saturating_add(added);

            let key = (next_air, taken_mask);
            let replace = match dedup.get(&key) {
                None => true,
                Some(&existing_idx) => {
                    let existing = arena[existing_idx];
                    (score, std::cmp::Reverse(jumps_used))
                        > (existing.score, std::cmp::Reverse(existing.jumps_used))
                }
            };
            if replace {
                let new_idx = arena.len();
                arena.push(PlanNode {
                    air: next_air,
                    jumps_used,
                    taken_mask,
                    score,
                    parent: Some(parent_idx),
                    jumped_tick,
                });
                dedup.insert(key, new_idx);
            }
        }

        if dedup.is_empty() {
            break;
        }
        let mut next_beam: Vec<usize> = dedup.into_values().collect();
        next_beam.sort_unstable_by(|&a, &b| {
            let na = arena[a];
            let nb = arena[b];
            (nb.score, std::cmp::Reverse(nb.jumps_used), nb.air == 0).cmp(&(
                na.score,
                std::cmp::Reverse(na.jumps_used),
                na.air == 0,
            ))
        });
        next_beam.truncate(BEAM_WIDTH);
        best_fallback = next_beam[0];
        beam = next_beam;
    }

    let chosen = beam
        .iter()
        .copied()
        .max_by_key(|&idx| {
            let n = arena[idx];
            (n.air == 0, n.score, std::cmp::Reverse(n.jumps_used))
        })
        .unwrap_or(best_fallback);

    let mut jumps = Vec::new();
    let mut cursor = Some(chosen);
    while let Some(idx) = cursor {
        let node = arena[idx];
        if let Some(tick) = node.jumped_tick {
            jumps.push(tick);
        }
        cursor = node.parent;
    }
    jumps.reverse();
    jumps
}

struct TelemetryTracker {
    events: u32,
    tap_xs: Vec<f64>,
    holds: Vec<f64>,
    rng: u32,
}

impl TelemetryTracker {
    fn new(seed: u32) -> Self {
        Self {
            events: 0,
            tap_xs: Vec::new(),
            holds: Vec::new(),
            rng: if seed == 0 { 0x9E37_79B9 } else { seed },
        }
    }

    fn record_jumps(&mut self, count: usize, seg_seed: u32) {
        self.rng ^= seg_seed;
        for _ in 0..count {
            self.events += 1;
            let (next_rng, dx) = rand_range(self.rng, 0, 520);
            let (next_rng, hold) = rand_range(next_rng, 45, 165);
            self.rng = next_rng;
            if self.tap_xs.len() < 160 {
                self.tap_xs.push((1600.0 + f64::from(dx)) / 10.0);
            }
            if self.holds.len() < 160 {
                self.holds.push(f64::from(hold));
            }
        }
    }

    fn snapshot_json(&self) -> String {
        let x_spread = if self.tap_xs.len() >= 2 {
            let (min_x, max_x) = self
                .tap_xs
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| {
                    (lo.min(v), hi.max(v))
                });
            ((max_x - min_x) * 10.0).round() / 10.0
        } else {
            0.0
        };

        let hold_std = if self.holds.len() >= 2 {
            let mean = self.holds.iter().sum::<f64>() / self.holds.len() as f64;
            let variance = self
                .holds
                .iter()
                .map(|&v| (v - mean) * (v - mean))
                .sum::<f64>()
                / self.holds.len() as f64;
            (variance.sqrt() * 10.0).round() / 10.0
        } else {
            0.0
        };

        json!({
            "events": self.events,
            "untrusted": 0,
            "x_spread": x_spread,
            "hold_std": hold_std,
        })
        .to_string()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/api_game_runner.rs"]
mod tests;
