import { Outlet } from 'react-router-dom';

export default function Content() {
  return (
    <main id="main-content" className="relative z-0 min-w-0 py-6 lg:py-10">
      <Outlet />
    </main>
  );
}
