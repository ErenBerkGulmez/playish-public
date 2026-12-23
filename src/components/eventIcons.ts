import {
  Castle,
  Crown,
  Eye,
  Flag,
  Flame,
  Gem,
  Handshake,
  Skull,
  Sparkles,
  Swords,
  Trophy,
  type LucideIcon,
} from "lucide-react";
import type { GameEventType } from "../types";

/** Zaman çizelgesinde her olay tipinin ikonu. */
export const EVENT_ICONS: Record<GameEventType, LucideIcon> = {
  ChampionKill: Swords,
  DoubleKill: Swords,
  TripleKill: Swords,
  QuadraKill: Swords,
  PentaKill: Swords,
  Death: Skull,
  Assist: Handshake,
  UltimateUsed: Sparkles,
  Ace: Trophy,
  DragonKill: Flame,
  BaronKill: Crown,
  RiftHerald: Eye,
  Atakhan: Crown,
  Tower: Castle,
  Inhibitor: Gem,
  GameEnd: Flag,
};
