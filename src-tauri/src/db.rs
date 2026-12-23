use crate::models::{ActivePlayer, Clip, GameEvent, GameEventType, HighlightClip, MatchRecord};
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// SQLite Persistence Layer for RiftPulse
/// Manages matches, timeline events, and highlight clips in a local SQLite database
/// with atomic transactions and crash-resilient storage.
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    /// Opens or creates the SQLite database at the specified path and runs migrations.
    pub fn open(db_path: &Path) -> Result<Self, rusqlite::Error> {
        if let Some(parent) = db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        let conn = Connection::open(db_path)?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;

        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS games (
                id TEXT PRIMARY KEY,
                started_at TEXT NOT NULL,
                ended_at TEXT,
                duration REAL NOT NULL,
                champion TEXT NOT NULL,
                summoner TEXT NOT NULL,
                video_path TEXT NOT NULL,
                encoder TEXT,
                fps INTEGER DEFAULT 30
            );

            CREATE TABLE IF NOT EXISTS events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                event_num INTEGER,
                game_id TEXT NOT NULL,
                event_type TEXT NOT NULL,
                event_time REAL NOT NULL,
                recording_time REAL,
                confidence REAL DEFAULT 1.0,
                killer_name TEXT,
                victim_name TEXT,
                spell_name TEXT,
                dragon_type TEXT,
                metadata_json TEXT,
                FOREIGN KEY (game_id) REFERENCES games(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS highlights (
                id TEXT PRIMARY KEY,
                game_id TEXT NOT NULL,
                start_time REAL NOT NULL,
                end_time REAL NOT NULL,
                duration REAL NOT NULL,
                video_path TEXT NOT NULL,
                title TEXT NOT NULL,
                events_json TEXT,
                FOREIGN KEY (game_id) REFERENCES games(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS clips (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                video_path TEXT NOT NULL,
                source_video_path TEXT NOT NULL,
                source_name TEXT NOT NULL,
                start_time REAL NOT NULL,
                end_time REAL NOT NULL,
                duration REAL NOT NULL,
                created_at TEXT NOT NULL,
                size_bytes INTEGER NOT NULL DEFAULT 0
            );

            CREATE INDEX IF NOT EXISTS idx_events_game_id ON events(game_id);
            CREATE INDEX IF NOT EXISTS idx_highlights_game_id ON highlights(game_id);
            "#,
        )?;

        // Sonradan eklenen sütunlar; zaten varsa hata yok sayılır.
        for column in [
            "creep_score INTEGER",
            "position TEXT",
            "game_mode TEXT",
            "segments_json TEXT",
        ] {
            let _ = conn.execute(&format!("ALTER TABLE games ADD COLUMN {}", column), []);
        }

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Saves or updates a full match record and its associated events and highlights.
    pub fn save_match(&self, record: &MatchRecord) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();

        conn.execute(
            r#"
            INSERT INTO games (id, started_at, duration, champion, summoner, video_path,
                               creep_score, position, game_mode, segments_json)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(id) DO UPDATE SET
                started_at = excluded.started_at,
                duration = excluded.duration,
                champion = excluded.champion,
                summoner = excluded.summoner,
                video_path = excluded.video_path,
                creep_score = excluded.creep_score,
                position = excluded.position,
                game_mode = excluded.game_mode,
                segments_json = excluded.segments_json
            "#,
            params![
                record.match_id,
                record.recorded_at,
                record.duration_seconds,
                record.active_player.champion_name,
                record.active_player.summoner_name,
                record.video_path,
                record.creep_score,
                record.position,
                record.game_mode,
                record
                    .segments
                    .as_ref()
                    .and_then(|s| serde_json::to_string(s).ok()),
            ],
        )?;

        // Delete old events for this game to re-insert cleanly
        let _ = conn.execute("DELETE FROM events WHERE game_id = ?1", params![record.match_id]);

        for event in &record.events {
            let event_type_str = serde_json::to_string(&event.event_type)
                .unwrap_or_default()
                .trim_matches('"')
                .to_string();
            let metadata_str = event.metadata.as_ref().map(|m| m.to_string());

            conn.execute(
                r#"
                INSERT INTO events (
                    event_num, game_id, event_type, event_time, recording_time,
                    confidence, killer_name, victim_name, spell_name, dragon_type, metadata_json
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                "#,
                params![
                    event.id,
                    record.match_id,
                    event_type_str,
                    event.event_time,
                    event.recording_time,
                    event.confidence.unwrap_or(1.0),
                    event.killer_name,
                    event.victim_name,
                    event.spell_name,
                    event.dragon_type,
                    metadata_str,
                ],
            )?;
        }

        // Save highlights
        for hl in &record.highlights {
            let events_json = serde_json::to_string(&hl.events).unwrap_or_default();
            conn.execute(
                r#"
                INSERT INTO highlights (id, game_id, start_time, end_time, duration, video_path, title, events_json)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                ON CONFLICT(id) DO UPDATE SET
                    start_time = excluded.start_time,
                    end_time = excluded.end_time,
                    duration = excluded.duration,
                    video_path = excluded.video_path,
                    title = excluded.title,
                    events_json = excluded.events_json
                "#,
                params![
                    hl.id,
                    hl.match_id,
                    hl.start_time,
                    hl.end_time,
                    hl.duration,
                    hl.video_path,
                    hl.title,
                    events_json,
                ],
            )?;
        }

        Ok(())
    }

    /// Loads all matches ordered by recorded date descending.
    pub fn get_all_matches(&self) -> Result<Vec<MatchRecord>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, started_at, duration, champion, summoner, video_path, creep_score, position, game_mode, segments_json FROM games ORDER BY started_at DESC",
        )?;

        let game_rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, f64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<u32>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
            ))
        })?;

        let mut matches = Vec::new();

        for game_res in game_rows {
            let (
                match_id,
                recorded_at,
                duration_seconds,
                champion_name,
                summoner_name,
                video_path,
                creep_score,
                position,
                game_mode,
                segments_json,
            ) = game_res?;

            // Fetch events for this match
            let mut event_stmt = conn.prepare(
                r#"
                SELECT event_num, event_type, event_time, recording_time, confidence,
                       killer_name, victim_name, spell_name, dragon_type, metadata_json
                FROM events WHERE game_id = ?1 ORDER BY event_time ASC
                "#,
            )?;

            let event_rows = event_stmt.query_map(params![match_id], |row| {
                let event_type_raw: String = row.get(1)?;
                let event_type = parse_event_type(&event_type_raw);
                let metadata_raw: Option<String> = row.get(9)?;
                let metadata = metadata_raw.and_then(|s| serde_json::from_str(&s).ok());

                Ok(GameEvent {
                    id: row.get::<_, Option<u32>>(0)?.unwrap_or(0),
                    event_type,
                    event_time: row.get(2)?,
                    recording_time: row.get(3)?,
                    confidence: row.get(4)?,
                    killer_name: row.get(5)?,
                    victim_name: row.get(6)?,
                    assisters: None,
                    spell_name: row.get(7)?,
                    dragon_type: row.get(8)?,
                    metadata,
                })
            })?;

            let mut events = Vec::new();
            for ev in event_rows {
                if let Ok(e) = ev {
                    events.push(e);
                }
            }

            // Fetch highlights for this match
            let mut hl_stmt = conn.prepare(
                r#"
                SELECT id, start_time, end_time, duration, video_path, title, events_json
                FROM highlights WHERE game_id = ?1 ORDER BY start_time ASC
                "#,
            )?;

            let hl_rows = hl_stmt.query_map(params![match_id], |row| {
                let events_json: Option<String> = row.get(6)?;
                let hl_events: Vec<GameEvent> = events_json
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default();

                Ok(HighlightClip {
                    id: row.get(0)?,
                    match_id: match_id.clone(),
                    start_time: row.get(1)?,
                    end_time: row.get(2)?,
                    duration: row.get(3)?,
                    video_path: row.get(4)?,
                    title: row.get(5)?,
                    events: hl_events,
                })
            })?;

            let mut highlights = Vec::new();
            for hl in hl_rows {
                if let Ok(h) = hl {
                    highlights.push(h);
                }
            }

            matches.push(MatchRecord {
                match_id,
                recorded_at,
                duration_seconds,
                video_path,
                active_player: ActivePlayer {
                    summoner_name,
                    champion_name,
                },
                events,
                highlights,
                creep_score,
                position,
                game_mode,
                segments: segments_json.and_then(|s| serde_json::from_str(&s).ok()),
                size_bytes: 0,
            });
        }

        Ok(matches)
    }

    /// Deletes a match and cascades to events and highlights.
    pub fn delete_match(&self, match_id: &str) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM highlights WHERE game_id = ?1", params![match_id])?;
        conn.execute("DELETE FROM events WHERE game_id = ?1", params![match_id])?;
        conn.execute("DELETE FROM games WHERE id = ?1", params![match_id])?;
        Ok(())
    }

    /// Saves a user-created clip.
    pub fn save_clip(&self, clip: &Clip) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO clips (id, name, video_path, source_video_path, source_name,
                               start_time, end_time, duration, created_at, size_bytes)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(id) DO UPDATE SET name = excluded.name
            "#,
            params![
                clip.id,
                clip.name,
                clip.video_path,
                clip.source_video_path,
                clip.source_name,
                clip.start_time,
                clip.end_time,
                clip.duration,
                clip.created_at,
                clip.size_bytes as i64,
            ],
        )?;
        Ok(())
    }

    /// Loads all user-created clips, newest first.
    pub fn get_clips(&self) -> Result<Vec<Clip>, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, name, video_path, source_video_path, source_name,
                   start_time, end_time, duration, created_at, size_bytes
            FROM clips ORDER BY created_at DESC
            "#,
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Clip {
                id: row.get(0)?,
                name: row.get(1)?,
                video_path: row.get(2)?,
                source_video_path: row.get(3)?,
                source_name: row.get(4)?,
                start_time: row.get(5)?,
                end_time: row.get(6)?,
                duration: row.get(7)?,
                created_at: row.get(8)?,
                size_bytes: row.get::<_, i64>(9)?.max(0) as u64,
            })
        })?;
        rows.collect()
    }

    pub fn rename_clip(&self, id: &str, name: &str) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE clips SET name = ?2 WHERE id = ?1", params![id, name])?;
        Ok(())
    }

    pub fn delete_clip(&self, id: &str) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM clips WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Synchronizes external JSON files into the SQLite database.
    pub fn sync_json_directory(&self, recordings_dir: &str) {
        let dir_path = PathBuf::from(recordings_dir);
        if let Ok(entries) = std::fs::read_dir(&dir_path) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) == Some("json") {
                    if let Ok(content) = std::fs::read_to_string(&path) {
                        if let Ok(record) = serde_json::from_str::<MatchRecord>(&content) {
                            let _ = self.save_match(&record);
                        }
                    }
                }
            }
        }
    }
}

fn parse_event_type(s: &str) -> GameEventType {
    match s {
        "ChampionKill" => GameEventType::ChampionKill,
        "DoubleKill" => GameEventType::DoubleKill,
        "TripleKill" => GameEventType::TripleKill,
        "QuadraKill" => GameEventType::QuadraKill,
        "PentaKill" => GameEventType::PentaKill,
        "Death" => GameEventType::Death,
        "Assist" => GameEventType::Assist,
        "UltimateUsed" => GameEventType::UltimateUsed,
        "Ace" => GameEventType::Ace,
        "DragonKill" => GameEventType::DragonKill,
        "BaronKill" => GameEventType::BaronKill,
        "RiftHerald" => GameEventType::RiftHerald,
        "Atakhan" => GameEventType::Atakhan,
        "Tower" => GameEventType::Tower,
        "Inhibitor" => GameEventType::Inhibitor,
        "GameEnd" => GameEventType::GameEnd,
        _ => GameEventType::ChampionKill,
    }
}
