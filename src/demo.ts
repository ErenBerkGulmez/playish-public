import type { GameEvent, GameEventType, MatchRecord } from "./types";

// Yalnızca tarayıcı önizlemesinde (Tauri dışında) kullanılan örnek veriler.

function events(kills: number, deaths: number, assists: number): GameEvent[] {
  const list: GameEvent[] = [];
  const push = (type: GameEventType, count: number) => {
    for (let i = 0; i < count; i++) {
      list.push({ id: list.length + 1, type, eventTime: 90 + list.length * 47 });
    }
  };
  push("ChampionKill", kills);
  push("Death", deaths);
  push("Assist", assists);
  return list;
}

function demo(
  id: number,
  hoursAgo: number,
  champion: string,
  position: string,
  duration: number,
  kda: [number, number, number],
  cs: number
): MatchRecord {
  const matchId = `DEMO-${id}`;
  return {
    matchId,
    recordedAt: new Date(Date.now() - hoursAgo * 3_600_000).toISOString(),
    durationSeconds: duration,
    videoPath: "",
    activePlayer: { summonerName: "DemoPlayer", championName: champion },
    events: events(...kda),
    highlights:
      id % 2 === 1
        ? [
            {
              id: `${matchId}-hl-1`,
              matchId,
              startTime: 132,
              endTime: 154,
              duration: 22,
              videoPath: "",
              events: [],
              title: "⚔️ Double Kill",
            },
          ]
        : [],
    creepScore: cs,
    position,
    gameMode: "CLASSIC",
  };
}

export const DEMO_MATCHES: MatchRecord[] = [
  demo(1, 1, "Aatrox", "TOP", 1725, [9, 2, 6], 246),
  demo(2, 3, "Jinx", "BOTTOM", 2052, [14, 4, 11], 312),
  demo(3, 5, "Yasuo", "MIDDLE", 1564, [6, 6, 9], 220),
  demo(4, 26, "Lee Sin", "JUNGLE", 1910, [8, 1, 5], 178),
  demo(5, 29, "Kai'Sa", "BOTTOM", 2320, [10, 3, 8], 280),
  demo(6, 52, "Ahri", "MIDDLE", 1335, [12, 3, 7], 210),
  demo(7, 76, "Thresh", "UTILITY", 1818, [2, 4, 21], 45),
  demo(8, 100, "Vayne", "BOTTOM", 2145, [16, 5, 8], 324),
  killsOnlyDemo(),
];

/** "Yalnızca kill'ler" kaydı: video dört kill bölümünden oluşur. */
function killsOnlyDemo(): MatchRecord {
  const segments = [
    { start: 0, duration: 18, sourceStart: 302, gameTime: 312 },
    { start: 18, duration: 26, sourceStart: 645, gameTime: 655 },
    { start: 44, duration: 16, sourceStart: 1094, gameTime: 1104 },
    { start: 60, duration: 20, sourceStart: 1480, gameTime: 1490 },
  ];
  const at = (id: number, type: GameEventType, video: number | undefined, game: number): GameEvent => ({
    id,
    type,
    eventTime: game,
    recordingTime: video,
    killerName: "DemoPlayer",
    victimName: "Rakip",
  });
  return {
    ...demo(9, 2, "Zed", "MIDDLE", 80, [5, 2, 0], 190),
    segments,
    events: [
      at(1, "ChampionKill", 10, 322),
      at(2, "ChampionKill", 30, 667),
      at(3, "DoubleKill", 34, 671),
      at(4, "ChampionKill", 34, 671),
      at(5, "ChampionKill", 54, 1114),
      at(6, "ChampionKill", 72, 1502),
      // Bölümlerin dışında: videoda yeri yok, yalnızca KDA'da sayılır
      at(7, "Death", undefined, 900),
      at(8, "Death", undefined, 1300),
    ],
  };
}
