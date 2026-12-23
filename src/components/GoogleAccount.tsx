import { useEffect, useRef, useState } from "react";
import { Loader2, LogOut } from "lucide-react";
import { useTrimmerStore } from "../store";
import { googleCancelLogin, googleLogin, googleLogout, googleStatus } from "../services/tauri";

// ─── Google Hesabı (sağ üst) ─────────────────────────────────────────────────
// Giriş yapılmışsa adı ve profil resmi, yoksa "Google ile giriş" düğmesi.
// Aynı giriş Drive'a paylaşma ve Drive'daki videoları izleme için kullanılır.

export default function GoogleAccount() {
  const google = useTrimmerStore((s) => s.google);
  const setGoogle = useTrimmerStore((s) => s.setGoogle);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    googleStatus()
      .then(setGoogle)
      .catch(() => setGoogle({ configured: false, profile: null }));
  }, [setGoogle]);

  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [open]);

  if (!google?.configured) return null;
  const profile = google.profile;

  const login = async () => {
    setBusy(true);
    setError(null);
    try {
      const p = await googleLogin();
      setGoogle({ configured: true, profile: p });
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  if (!profile) {
    return (
      <div className="relative">
        <button
          onClick={busy ? () => googleCancelLogin() : login}
          title={
            busy
              ? "Tarayıcıda girişi bitirin ya da iptal etmek için tıklayın"
              : "Google hesabınla giriş yap (Drive'a paylaşmak için)"
          }
          className="flex items-center gap-2 bg-surface-container-low hover:bg-surface-container px-3 py-1.5 rounded-full type-body-sm font-medium text-on-surface transition-colors cursor-pointer"
        >
          {busy ? <Loader2 size={15} className="animate-spin" /> : <GoogleMark />}
          {busy ? "Tarayıcıda giriş yapın… · İptal" : "Google ile giriş"}
        </button>
        {error && !busy && (
          <p className="absolute right-0 top-full mt-2 w-72 p-2 rounded-lg bg-surface-container-high ring-1 ring-error/50 type-body-sm text-error z-50">
            {error}
          </p>
        )}
      </div>
    );
  }

  return (
    <div className="relative" ref={ref}>
      <button
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        title={profile.email}
        className="flex items-center gap-2 pl-1 pr-3 py-1 rounded-full hover:bg-surface-container-low transition-colors cursor-pointer"
      >
        <ProfilePicture profile={profile} />
        <span className="type-title-sm text-on-surface max-w-40 truncate">{profile.name}</span>
      </button>
      {open && (
        <div className="absolute right-0 top-full mt-2 z-50 w-64 py-1 rounded-lg bg-surface-container-high ring-1 ring-surface-variant shadow-xl">
          <div className="px-3 py-2 flex items-center gap-2.5">
            <ProfilePicture profile={profile} />
            <div className="min-w-0">
              <div className="type-title-sm text-on-surface truncate">{profile.name}</div>
              <div className="type-body-sm text-on-surface-variant truncate">{profile.email}</div>
            </div>
          </div>
          <div className="h-px my-1 bg-surface-variant/60" />
          <button
            onClick={async () => {
              setOpen(false);
              await googleLogout();
              setGoogle({ configured: true, profile: null });
            }}
            className="w-full flex items-center gap-2 px-3 py-2 type-body-sm text-on-surface hover:bg-surface-container-highest cursor-pointer"
          >
            <LogOut size={14} />
            Çıkış yap
          </button>
        </div>
      )}
    </div>
  );
}

function ProfilePicture({ profile }: { profile: { name: string; picture?: string | null } }) {
  const [failed, setFailed] = useState(false);
  if (profile.picture && !failed) {
    return (
      <img
        src={profile.picture}
        alt=""
        referrerPolicy="no-referrer"
        onError={() => setFailed(true)}
        className="w-8 h-8 rounded-full ring-1 ring-surface-variant object-cover"
        draggable={false}
      />
    );
  }
  return (
    <div className="w-8 h-8 rounded-full ring-1 ring-surface-variant bg-surface-container-high flex items-center justify-center type-title-sm text-primary">
      {profile.name.trim().charAt(0).toUpperCase() || "?"}
    </div>
  );
}

/** Google "G" işareti */
function GoogleMark() {
  return (
    <svg width="15" height="15" viewBox="0 0 48 48" aria-hidden="true">
      <path fill="#FFC107" d="M43.6 20.5H42V20H24v8h11.3C33.7 32.7 29.2 36 24 36c-6.6 0-12-5.4-12-12s5.4-12 12-12c3.1 0 5.8 1.2 7.9 3.1l5.7-5.7C34 6.1 29.3 4 24 4 12.9 4 4 12.9 4 24s8.9 20 20 20 20-8.9 20-20c0-1.3-.1-2.4-.4-3.5z" />
      <path fill="#FF3D00" d="M6.3 14.7l6.6 4.8C14.7 15.1 19 12 24 12c3.1 0 5.8 1.2 7.9 3.1l5.7-5.7C34 6.1 29.3 4 24 4 16.3 4 9.7 8.3 6.3 14.7z" />
      <path fill="#4CAF50" d="M24 44c5.2 0 9.9-2 13.4-5.2l-6.2-5.2C29.2 35.1 26.7 36 24 36c-5.2 0-9.6-3.3-11.3-7.9l-6.5 5C9.5 39.6 16.2 44 24 44z" />
      <path fill="#1976D2" d="M43.6 20.5H42V20H24v8h11.3c-.8 2.2-2.2 4.2-4.1 5.6l6.2 5.2C37 39.2 44 34 44 24c0-1.3-.1-2.4-.4-3.5z" />
    </svg>
  );
}
