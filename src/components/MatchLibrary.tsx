import { useEffect, useMemo, useRef, useState } from "react";
import { useTrimmerStore } from "../store";
import type { MatchRecord } from "../types";
import {
  getRecordedMatches,
  openInExplorer,
  deleteMatch as apiDeleteMatch,
  isTauri,
  askConfirm,
} from "../services/tauri";
import { DEMO_MATCHES } from "../demo";
import {
  daysAgo,
  formatClock,
  formatLongDate,
  formatWhen,
  getKda,
  getMatchSubtitle,
} from "../format";
import Thumbnail from "./Thumbnail";
import { BulkDeleteToolbar, SelectOverlay, useBulkSelection, type BulkSelection } from "./BulkDelete";
import {
  ArrowRight,
  ArrowUpDown,
  FileVideo,
  FolderOpen,
  LayoutGrid,
  List,
  MoreVertical,
  Trash2,
} from "lucide-react";

type SortKey = "newest" | "oldest" | "longest" | "kda";
type Layout = "grid" | "list";

const SORT_LABELS: Record<SortKey, string> = {
  newest: "Tarihe Göre Sırala: En Yeni",
  oldest: "Tarihe Göre Sırala: En Eski",
  longest: "En Uzun Süre",
  kda: "En Yüksek KDA",
};

function kdaRatio(match: MatchRecord): number {
  const { kills, deaths, assists } = getKda(match.events);
  return (kills + assists) / Math.max(1, deaths);
}

/** Maç listesini yükler; yeni bir kayıt tamamlandığında yeniler. */
export function useMatches() {
  const libraryVersion = useTrimmerStore((s) => s.libraryVersion);
  const [matches, setMatches] = useState<MatchRecord[]>([]);
  const [isLoading, setIsLoading] = useState(true);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      const loaded = isTauri() ? await getRecordedMatches() : DEMO_MATCHES;
      if (!cancelled) {
        setMatches(loaded);
        setIsLoading(false);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [libraryVersion]);

  return { matches, setMatches, isLoading };
}

// ─── Match Library Component ─────────────────────────────────────────────────

export default function MatchLibrary() {
  const { setCurrentMatch, searchQuery } = useTrimmerStore();
  const { matches, setMatches, isLoading } = useMatches();
  const [sortKey, setSortKey] = useState<SortKey>("newest");
  const [layout, setLayout] = useState<Layout>("grid");

  const visible = useMemo(() => {
    const q = searchQuery.trim().toLocaleLowerCase("tr");
    const filtered = q
      ? matches.filter((m) =>
          [m.activePlayer.championName, m.activePlayer.summonerName, getMatchSubtitle(m)]
            .join(" ")
            .toLocaleLowerCase("tr")
            .includes(q)
        )
      : matches;

    const sorted = [...filtered];
    switch (sortKey) {
      case "newest":
        sorted.sort((a, b) => b.recordedAt.localeCompare(a.recordedAt));
        break;
      case "oldest":
        sorted.sort((a, b) => a.recordedAt.localeCompare(b.recordedAt));
        break;
      case "longest":
        sorted.sort((a, b) => b.durationSeconds - a.durationSeconds);
        break;
      case "kda":
        sorted.sort((a, b) => kdaRatio(b) - kdaRatio(a));
        break;
    }
    return sorted;
  }, [matches, searchQuery, sortKey]);

  // Tarihe göre sıralamada bölümlere ayır; diğer sıralamalarda tek liste.
  const sections = useMemo(() => {
    if (sortKey !== "newest" && sortKey !== "oldest") {
      return [{ key: "all", title: SORT_LABELS[sortKey], subtitle: "", dot: "bg-primary", items: visible }];
    }

    const now = new Date();
    const yesterday = new Date(now.getTime() - 86_400_000);
    const today = visible.filter((m) => daysAgo(m.recordedAt, now) <= 0);
    const yday = visible.filter((m) => daysAgo(m.recordedAt, now) === 1);
    const older = visible.filter((m) => daysAgo(m.recordedAt, now) > 1);
    const olderThisWeek = older.length > 0 && older.every((m) => daysAgo(m.recordedAt, now) < 7);

    const list = [
      { key: "today", title: "Bugün", subtitle: formatLongDate(now), dot: "bg-primary", items: today },
      { key: "yesterday", title: "Dün", subtitle: formatLongDate(yesterday), dot: "bg-secondary", items: yday },
      {
        key: "older",
        title: "Daha Eski Kayıtlar",
        subtitle: olderThisWeek ? "Bu Hafta" : "",
        dot: "bg-outline",
        items: older,
      },
    ].filter((s) => s.items.length > 0);

    return sortKey === "oldest" ? list.reverse() : list;
  }, [visible, sortKey]);

  const bulkItems = useMemo(
    () => visible.map((m) => ({ id: m.matchId, sizeBytes: m.sizeBytes ?? 0 })),
    [visible]
  );
  const selection = useBulkSelection(bulkItems);

  const handleBulkDelete = async (ids: string[]) => {
    const deleted: string[] = [];
    for (const id of ids) {
      if (await apiDeleteMatch(id)) deleted.push(id);
    }
    const gone = new Set(deleted);
    setMatches((prev) => prev.filter((m) => !gone.has(m.matchId)));
    return deleted;
  };

  const handleDelete = async (match: MatchRecord) => {
    if (!(await askConfirm(`${match.activePlayer.championName} maç kaydı kalıcı olarak silinsin mi?`))) return;
    const ok = await apiDeleteMatch(match.matchId);
    if (ok) {
      setMatches((prev) => prev.filter((m) => m.matchId !== match.matchId));
    }
  };

  return (
    <div className="h-full overflow-y-auto p-5">
      <div className="flex flex-col w-full gap-5">
        {/* ─── Toolbar ──────────────────────────────────────────────────── */}
        <div className="flex flex-wrap items-center justify-between gap-3 bg-surface-container-low px-5 py-3 rounded-xl">
          <div className="flex items-baseline gap-2">
            <h1 className="type-headline-lg tracking-tight">Kayıtlı Maçlar</h1>
            <span className="type-code-stats text-on-surface-variant bg-surface-container px-2 py-0.5 rounded-full">
              {matches.length} Maç
            </span>
          </div>

          <div className="flex items-center gap-2">
            <BulkDeleteToolbar
              selection={selection}
              unit="maç kaydı"
              disabled={visible.length === 0}
              onDelete={handleBulkDelete}
            />
            {!selection.active && (
              <>
                <div className="flex items-center bg-surface-container-lowest rounded-lg px-2.5 py-1.5 gap-2 ring-1 ring-surface-variant/40">
                  <ArrowUpDown size={15} className="text-on-surface-variant" />
                  <select
                    value={sortKey}
                    onChange={(e) => setSortKey(e.target.value as SortKey)}
                    aria-label="Sıralama"
                    className="bg-transparent type-body-sm text-on-surface focus:outline-none cursor-pointer"
                  >
                    {(Object.keys(SORT_LABELS) as SortKey[]).map((key) => (
                      <option key={key} value={key} className="bg-surface-container">
                        {SORT_LABELS[key]}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="flex items-center bg-surface-container-lowest p-1 rounded-lg gap-0.5 ring-1 ring-surface-variant/40">
                  {(
                    [
                      ["grid", LayoutGrid, "Izgara Görünümü"],
                      ["list", List, "Liste Görünümü"],
                    ] as const
                  ).map(([value, Icon, title]) => (
                    <button
                      key={value}
                      onClick={() => setLayout(value)}
                      title={title}
                      aria-pressed={layout === value}
                      className={`p-1.5 rounded flex items-center justify-center transition-colors cursor-pointer ${
                        layout === value
                          ? "bg-surface-container-high text-on-surface"
                          : "text-on-surface-variant hover:text-on-surface"
                      }`}
                    >
                      <Icon size={18} />
                    </button>
                  ))}
                </div>
              </>
            )}
          </div>
        </div>

        {/* ─── İçerik ───────────────────────────────────────────────────── */}
        {isLoading ? (
          <p className="type-body-md text-on-surface-variant px-1">Maçlar yükleniyor...</p>
        ) : matches.length === 0 ? (
          <EmptyState />
        ) : visible.length === 0 ? (
          <p className="type-body-md text-on-surface-variant px-1">
            “{searchQuery}” için kayıt bulunamadı.
          </p>
        ) : (
          <div className="flex flex-col gap-8 w-full">
            {sections.map((section) => (
              <section key={section.key} className="flex flex-col gap-3">
                <div className="flex items-center gap-2 pb-1 border-b border-surface-variant/40">
                  <span className={`w-2 h-2 rounded-full ${section.dot}`} />
                  <h2 className="type-title-sm tracking-wide">{section.title}</h2>
                  {section.subtitle && (
                    <span className="type-body-sm text-on-surface-variant">{section.subtitle}</span>
                  )}
                  <span className="type-code-stats text-on-surface-variant bg-surface-container px-2 py-0.5 rounded-full">
                    {section.items.length} Kayıt
                  </span>
                </div>

                {layout === "grid" ? (
                  <div className="grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-3 w-full">
                    {section.items.map((match) => (
                      <MatchCard
                        key={match.matchId}
                        match={match}
                        selection={selection}
                        onOpen={() => setCurrentMatch(match)}
                        onDelete={() => handleDelete(match)}
                      />
                    ))}
                  </div>
                ) : (
                  <div className="flex flex-col gap-2 w-full">
                    {section.items.map((match) => (
                      <MatchRow
                        key={match.matchId}
                        match={match}
                        selection={selection}
                        onOpen={() => setCurrentMatch(match)}
                        onDelete={() => handleDelete(match)}
                      />
                    ))}
                  </div>
                )}
              </section>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

// ─── Kart ve Satır ──────────────────────────────────────────────────────────

interface MatchItemProps {
  match: MatchRecord;
  onOpen: () => void;
  onDelete: () => void;
  selection: BulkSelection;
}

function SelectMatch({ match, selection }: MatchItemProps) {
  if (!selection.active) return null;
  return (
    <SelectOverlay
      checked={selection.isSelected(match.matchId)}
      label={`${match.activePlayer.championName} maçını seç`}
      onToggle={() => selection.toggle(match.matchId)}
    />
  );
}

function Stats({ match }: { match: MatchRecord }) {
  const { kills, deaths, assists } = getKda(match.events);
  return (
    <div className="flex items-center gap-3">
      <div className="flex flex-col">
        <span className="type-code-stats text-on-surface-variant uppercase">KDA</span>
        <span className="type-code-timecode font-semibold">
          {kills} / {deaths} / {assists}
        </span>
      </div>
      <div className="w-px h-6 bg-surface-variant" />
      <div className="flex flex-col">
        <span className="type-code-stats text-on-surface-variant uppercase">Minyon</span>
        <span className="type-code-timecode">
          {match.creepScore != null ? `${match.creepScore} CS` : "—"}
        </span>
      </div>
    </div>
  );
}

function Actions({ match, onOpen, onDelete }: MatchItemProps) {
  const [menuOpen, setMenuOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!menuOpen) return;
    const close = (e: MouseEvent) => {
      if (!menuRef.current?.contains(e.target as Node)) setMenuOpen(false);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [menuOpen]);

  return (
    <div className="flex items-center gap-1">
      <button
        onClick={onOpen}
        className="bg-surface-container-high hover:bg-primary-container hover:text-on-primary-container text-on-surface px-3 py-1.5 rounded-lg type-body-sm font-medium transition-colors flex items-center gap-1 cursor-pointer"
      >
        <span>İzle</span>
        <ArrowRight size={14} />
      </button>

      <div className="relative" ref={menuRef}>
        <button
          onClick={() => setMenuOpen((o) => !o)}
          aria-label="Diğer işlemler"
          aria-expanded={menuOpen}
          className="p-1.5 text-on-surface-variant hover:text-on-surface rounded-lg transition-colors cursor-pointer"
        >
          <MoreVertical size={18} />
        </button>
        {menuOpen && (
          <div className="absolute right-0 bottom-full mb-1 z-30 w-44 py-1 rounded-lg bg-surface-container-high ring-1 ring-surface-variant shadow-xl">
            <button
              onClick={() => {
                setMenuOpen(false);
                openInExplorer(match.videoPath);
              }}
              className="w-full flex items-center gap-2 px-3 py-2 type-body-sm text-on-surface hover:bg-surface-container-highest cursor-pointer"
            >
              <FolderOpen size={14} />
              Klasörde Göster
            </button>
            <button
              onClick={() => {
                setMenuOpen(false);
                onDelete();
              }}
              className="w-full flex items-center gap-2 px-3 py-2 type-body-sm text-error hover:bg-surface-container-highest cursor-pointer"
            >
              <Trash2 size={14} />
              Kaydı Sil
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

function MatchCard(props: MatchItemProps) {
  const { match, onOpen } = props;
  return (
    <div className="group relative flex flex-col bg-surface-container-low hover:bg-surface-container transition-all duration-200 rounded-xl shadow-sm">
      <SelectMatch {...props} />
      <button
        onClick={onOpen}
        aria-label={`${match.activePlayer.championName} maçını izle`}
        className="relative w-full aspect-video overflow-hidden rounded-t-xl bg-surface-container-lowest cursor-pointer"
      >
        <Thumbnail
          videoPath={match.videoPath}
          seekSeconds={match.durationSeconds * 0.4}
          fallbackLabel={match.activePlayer.championName}
          alt={`${match.activePlayer.championName} maç kaydı`}
        />
        <div className="absolute inset-0 bg-gradient-to-t from-surface-container-lowest/80 via-transparent to-transparent" />
        <div className="absolute bottom-2.5 right-2.5 bg-surface-container-lowest/90 px-2 py-0.5 rounded type-code-timecode backdrop-blur-md">
          {formatClock(match.durationSeconds)}
        </div>
      </button>

      <div className="p-3 flex flex-col gap-2 flex-1 justify-between">
        <div>
          <div className="flex items-center justify-between mb-1 gap-2">
            <span className="type-title-sm truncate">{match.activePlayer.championName}</span>
            <span className="type-body-sm text-on-surface-variant whitespace-nowrap">
              {formatWhen(match.recordedAt)}
            </span>
          </div>
          <p className="type-body-sm text-on-surface-variant truncate">{getMatchSubtitle(match)}</p>
        </div>
        <div className="flex items-center justify-between pt-1">
          <Stats match={match} />
          <Actions {...props} />
        </div>
      </div>
    </div>
  );
}

function MatchRow(props: MatchItemProps) {
  const { match, onOpen } = props;
  return (
    <div className="group relative flex items-center gap-4 p-2 pr-3 bg-surface-container-low hover:bg-surface-container transition-colors rounded-xl">
      <SelectMatch {...props} />
      <button
        onClick={onOpen}
        aria-label={`${match.activePlayer.championName} maçını izle`}
        className="relative flex-shrink-0 w-40 aspect-video overflow-hidden rounded-lg bg-surface-container-lowest cursor-pointer"
      >
        <Thumbnail
          videoPath={match.videoPath}
          seekSeconds={match.durationSeconds * 0.4}
          fallbackLabel={match.activePlayer.championName}
          alt={`${match.activePlayer.championName} maç kaydı`}
        />
        <div className="absolute bottom-1.5 right-1.5 bg-surface-container-lowest/90 px-1.5 py-0.5 rounded type-code-stats">
          {formatClock(match.durationSeconds)}
        </div>
      </button>
      <div className="flex-1 min-w-0">
        <div className="type-title-sm truncate">{match.activePlayer.championName}</div>
        <p className="type-body-sm text-on-surface-variant truncate">{getMatchSubtitle(match)}</p>
      </div>
      <span className="type-body-sm text-on-surface-variant whitespace-nowrap w-24 text-right">
        {formatWhen(match.recordedAt)}
      </span>
      <Stats match={match} />
      <Actions {...props} />
    </div>
  );
}

function EmptyState() {
  return (
    <div className="flex flex-col items-center gap-3 text-center max-w-md mx-auto py-16">
      <div className="p-4 rounded-xl bg-surface-container-low">
        <FileVideo size={36} className="text-on-surface-variant" />
      </div>
      <h2 className="type-headline-md">Henüz kayıt yok</h2>
      <p className="type-body-md text-on-surface-variant">
        playish.co açıkken bir League of Legends maçına girdiğinizde kayıt otomatik başlar ve maç
        bitince burada görünür.
      </p>
    </div>
  );
}
