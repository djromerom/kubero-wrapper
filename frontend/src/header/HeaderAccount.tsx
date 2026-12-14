import { useEffect, useRef, useState } from 'react';
import { IconBell, IconUser } from '@tabler/icons-react';
import { api, type GithubStatus } from '../api';
import { useAuth } from '../login/AuthContext';
import ProfilePanel from './ProfilePanel';
import NotificationsPanel from './NotificationsPanel';

export default function HeaderAccount() {
  const { user } = useAuth();
  const [activePanel, setActivePanel] = useState<'notifications' | 'profile' | null>(null);
  const [githubStatus, setGithubStatus] = useState<GithubStatus | null>(null);
  const [failedAvatarUrl, setFailedAvatarUrl] = useState<string | null>(null);
  const accountRef = useRef<HTMLDivElement>(null);
  const profileButtonRef = useRef<HTMLButtonElement>(null);
  const notificationsButtonRef = useRef<HTMLButtonElement>(null);
  const profileOpen = activePanel === 'profile';
  const notificationsOpen = activePanel === 'notifications';
  const profileName = (githubStatus?.linked && githubStatus.login) || user?.name || 'Mi cuenta';
  const githubUserId = githubStatus?.linked ? githubStatus.github_user_id : undefined;
  const avatarUrl = githubUserId ? `https://avatars.githubusercontent.com/u/${githubUserId}?v=4&s=80` : null;

  useEffect(() => {
    let active = true;
    api.githubStatus().then((status) => {
      if (active) setGithubStatus((current) => current ?? status);
    }).catch(() => undefined);
    return () => { active = false; };
  }, []);

  useEffect(() => {
    if (!activePanel) return;
    const dismiss = (event: PointerEvent) => {
      if (event.target instanceof Node && !accountRef.current?.contains(event.target))
        setActivePanel(null);
    };
    document.addEventListener('pointerdown', dismiss);
    return () => document.removeEventListener('pointerdown', dismiss);
  }, [activePanel]);

  function handleKeyDown(event: React.KeyboardEvent<HTMLDivElement>) {
    if (event.key !== 'Escape' || !activePanel) return;
    const trigger = activePanel === 'profile' ? profileButtonRef : notificationsButtonRef;
    trigger.current?.focus();
    setActivePanel(null);
  }

  return (
    <div ref={accountRef} className="ml-auto flex min-w-0 max-w-full items-center gap-3 sm:gap-4 md:relative md:col-start-3 md:ml-0 md:justify-self-end" onKeyDown={handleKeyDown}>
      <div className="shrink-0 md:relative">
        <button
          ref={notificationsButtonRef}
          type="button"
          aria-label="Notificaciones"
          title="Notificaciones"
          aria-expanded={notificationsOpen}
          aria-controls={notificationsOpen ? 'notifications-panel' : undefined}
          onClick={() => setActivePanel((panel) => panel === 'notifications' ? null : 'notifications')}
          className="grid size-10 place-items-center rounded-lg hover:bg-atlas-mist aria-expanded:bg-atlas-mist"
        >
          <IconBell size={21} stroke={1.8} aria-hidden="true" />
        </button>
        {notificationsOpen && <NotificationsPanel />}
      </div>
      <button ref={profileButtonRef} type="button" aria-label="Ver mi perfil" title={profileName} aria-expanded={profileOpen} aria-controls={profileOpen ? 'account-panel' : undefined} onClick={() => setActivePanel((panel) => panel === 'profile' ? null : 'profile')} className="grid size-10 shrink-0 place-items-center rounded-lg hover:bg-atlas-mist aria-expanded:bg-atlas-mist">
        <span className="grid size-6 shrink-0 place-items-center" aria-hidden="true">
          {avatarUrl && avatarUrl !== failedAvatarUrl ? (
            <img src={avatarUrl} alt="" referrerPolicy="no-referrer" className="size-full rounded-full object-cover" onError={() => setFailedAvatarUrl(avatarUrl)} />
          ) : (
            <IconUser size={21} stroke={1.8} />
          )}
        </span>
      </button>
      {profileOpen && (
        <section id="account-panel" aria-label="Mi perfil" className="absolute top-full -right-6 z-50 mt-2 max-h-[60dvh] w-80 max-w-[calc(100vw-1.5rem)] overflow-y-auto rounded-xl border border-atlas-mist bg-white p-4 shadow-lg md:right-0 md:max-w-none">
          <ProfilePanel user={user} githubStatus={githubStatus} onGithubStatusChange={setGithubStatus} onClose={() => setActivePanel(null)} />
        </section>
      )}
    </div>
  );
}
