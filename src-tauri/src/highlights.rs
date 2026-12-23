use crate::models::{GameEvent, GameEventType, HighlightClip};

/// Highlight Engine & Overlapping Segment Merger
/// Calculates highlight time windows around notable events, merges intersecting skirmishes,
/// and returns them as time ranges inside the full match video (no files are written).
pub struct HighlightEngine;

#[derive(Debug, Clone)]
struct RawHighlightWindow {
    start_time: f64,
    end_time: f64,
    events: Vec<GameEvent>,
}

impl HighlightEngine {
    /// Returns default (before_seconds, after_seconds) padding for each event type.
    pub fn get_event_window(event_type: &GameEventType) -> (f64, f64) {
        match event_type {
            GameEventType::PentaKill => (12.0, 20.0),
            GameEventType::QuadraKill => (10.0, 18.0),
            GameEventType::TripleKill => (10.0, 16.0),
            GameEventType::DoubleKill => (10.0, 14.0),
            GameEventType::ChampionKill => (10.0, 12.0),
            GameEventType::Death => (8.0, 5.0),
            GameEventType::Assist => (8.0, 10.0),
            GameEventType::UltimateUsed => (5.0, 10.0),
            GameEventType::BaronKill => (15.0, 15.0),
            GameEventType::DragonKill => (12.0, 12.0),
            GameEventType::RiftHerald | GameEventType::Atakhan => (10.0, 10.0),
            GameEventType::Tower | GameEventType::Inhibitor => (8.0, 8.0),
            GameEventType::Ace => (10.0, 12.0),
            GameEventType::GameEnd => (10.0, 10.0),
        }
    }

    /// Merges overlapping or closely clustered event windows into continuous highlight clips.
    pub fn calculate_merged_highlights(
        match_id: &str,
        events: &[GameEvent],
        max_duration: f64,
    ) -> Vec<HighlightClip> {
        if events.is_empty() {
            return Vec::new();
        }

        // 1. Construct individual windows
        let mut raw_windows: Vec<RawHighlightWindow> = events
            .iter()
            .filter(|e| e.event_type != GameEventType::GameEnd)
            .map(|e| {
                let (before, after) = Self::get_event_window(&e.event_type);
                // Use recording_time if available, otherwise event_time
                let center_time = e.recording_time.unwrap_or(e.event_time);
                let start_time = (center_time - before).max(0.0);
                let end_time = (center_time + after).min(max_duration);

                RawHighlightWindow {
                    start_time,
                    end_time,
                    events: vec![e.clone()],
                }
            })
            .collect();

        // Sort by start time
        raw_windows.sort_by(|a, b| a.start_time.partial_cmp(&b.start_time).unwrap_or(std::cmp::Ordering::Equal));

        // 2. Merge overlapping windows (merge buffer: 3.0 seconds)
        let merge_buffer = 3.0;
        let mut merged: Vec<RawHighlightWindow> = Vec::new();

        for window in raw_windows {
            if let Some(last) = merged.last_mut() {
                if window.start_time <= last.end_time + merge_buffer {
                    // Overlapping or adjacent — merge!
                    last.end_time = last.end_time.max(window.end_time);
                    for ev in window.events {
                        if !last.events.iter().any(|existing| existing.id == ev.id) {
                            last.events.push(ev);
                        }
                    }
                    continue;
                }
            }
            merged.push(window);
        }

        // 3. Convert merged windows into HighlightClips with titles
        merged
            .into_iter()
            .enumerate()
            .map(|(idx, w)| {
                let duration = (w.end_time - w.start_time).max(1.0);
                let title = Self::generate_highlight_title(&w.events);
                HighlightClip {
                    id: format!("{}-hl-{}", match_id, idx + 1),
                    match_id: match_id.to_string(),
                    start_time: w.start_time,
                    end_time: w.end_time,
                    duration,
                    video_path: String::new(),
                    events: w.events,
                    title,
                }
            })
            .collect()
    }

    /// Generates a descriptive title for a merged highlight.
    fn generate_highlight_title(events: &[GameEvent]) -> String {
        if events.iter().any(|e| e.event_type == GameEventType::PentaKill) {
            return "🔥 PENTAKILL".to_string();
        }
        if events.iter().any(|e| e.event_type == GameEventType::QuadraKill) {
            return "⚡ Quadra Kill".to_string();
        }
        if events.iter().any(|e| e.event_type == GameEventType::TripleKill) {
            return "💥 Triple Kill".to_string();
        }
        if events.iter().any(|e| e.event_type == GameEventType::BaronKill) {
            return "👾 Baron Nashor Skirmish".to_string();
        }
        if events.iter().any(|e| e.event_type == GameEventType::DragonKill) {
            return "🐉 Dragon Contest".to_string();
        }
        if events.iter().any(|e| e.event_type == GameEventType::DoubleKill) {
            return "⚔️ Double Kill".to_string();
        }
        if events.iter().any(|e| e.event_type == GameEventType::Ace) {
            return "👑 ACE!".to_string();
        }
        if let Some(first) = events.first() {
            match first.event_type {
                GameEventType::ChampionKill => format!("⚔️ Kill vs {}", first.victim_name.as_deref().unwrap_or("Enemy")),
                GameEventType::Assist => "🤝 Teamfight Assist".to_string(),
                GameEventType::UltimateUsed => "⚡ Ultimate Teamfight".to_string(),
                GameEventType::Tower => "🏰 Tower Demolition".to_string(),
                GameEventType::Inhibitor => "💎 Inhibitor Destroyed".to_string(),
                GameEventType::RiftHerald => "👁️ Rift Herald Secured".to_string(),
                GameEventType::Atakhan => "👹 Atakhan Defeated".to_string(),
                GameEventType::Death => "💀 Shutdown / Death".to_string(),
                _ => "Highlight Clip".to_string(),
            }
        } else {
            "Highlight Clip".to_string()
        }
    }
}
