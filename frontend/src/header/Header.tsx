import { Link } from 'react-router-dom';
import AtlasBrand from '../shared/AtlasBrand';
import HeaderAccount from './HeaderAccount';
import HeaderNavigation from './HeaderNavigation';

export default function Header() {
  return (
    <header className="relative z-20 flex flex-wrap items-center gap-x-3 gap-y-1 py-2 md:grid md:grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)]">
      <Link to="/projects" aria-label="Atlas, mis proyectos" title="Atlas" className="inline-flex shrink-0 items-center rounded-lg md:col-start-1 md:justify-self-start">
        <AtlasBrand />
      </Link>
      <HeaderNavigation />
      <HeaderAccount />
    </header>
  );
}
