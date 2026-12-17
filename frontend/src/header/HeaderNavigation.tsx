import { NavLink } from 'react-router-dom';
import { IconFolder, IconFolders, IconServer, IconUsers } from '@tabler/icons-react';
import { useAuth } from '../login/AuthContext';

const navigationLinks = [
  { to: '/projects', label: 'Mis proyectos', Icon: IconFolder, stroke: 2.4 },
  { to: '/admin/projects', label: 'Proyectos de la plataforma', Icon: IconFolders, role: 'admin' },
  { to: '/admin', label: 'Clúster', Icon: IconServer, role: 'admin', end: true },
  { to: '/admin/users', label: 'Usuarios', Icon: IconUsers, role: 'atlas' },
];

export default function HeaderNavigation() {
  const { user } = useAuth();
  const visibleLinks = navigationLinks.filter((link) => !link.role || link.role === user?.role);
  if (visibleLinks.length < 2) return null;

  const navClass = ({ isActive }: { isActive: boolean }) =>
    `grid size-10 place-items-center rounded-lg ${isActive ? 'bg-atlas-red text-white' : 'text-atlas-muted hover:bg-atlas-mist hover:text-atlas-ink'}`;
  return (
    <nav aria-label="Navegación principal" className="order-last flex w-full min-w-0 flex-wrap justify-center gap-1 md:order-none md:col-start-2 md:w-auto">
      {visibleLinks.map(({ to, label, Icon, stroke = 1.8, end }) => (
        <NavLink key={to} to={to} end={end} aria-label={label} title={label} className={navClass}>
          <Icon size={21} stroke={stroke} aria-hidden="true" className="shrink-0" />
        </NavLink>
      ))}
    </nav>
  );
}
