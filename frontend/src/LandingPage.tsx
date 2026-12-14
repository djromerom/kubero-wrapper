import { Link, Navigate, useLocation } from 'react-router-dom';
import { useAuth } from './login/AuthContext';
import AtlasBrand from './shared/AtlasBrand';

export default function LandingPage() {
  const { token } = useAuth();
  const { search, hash } = useLocation();

  if (token) return <Navigate to={{ pathname: '/projects', search, hash }} replace />;

  return (
    <div className="bg-white p-3">
      <div className="mx-auto flex min-h-[calc(100dvh-1.5rem)] max-w-7xl flex-col px-6 lg:px-10">
        <header className="flex items-center justify-between gap-2 rounded-2xl bg-atlas-mist p-2 md:px-3">
          <Link to="/" className="flex items-center gap-1 rounded-lg text-xl font-semibold tracking-tight">
            <AtlasBrand />
            Atlas
          </Link>
          <Link to="/login" className="rounded-lg bg-atlas-red px-3 py-2.5 text-center text-sm font-semibold text-white hover:bg-atlas-ink sm:px-4">
            Iniciar sesión
          </Link>
        </header>

        <main className="grid flex-1 items-center py-8">
          <section className="rounded-3xl bg-atlas-mist px-6 py-16 text-center sm:px-12 sm:py-24">
            <h1 className="mx-auto max-w-3xl text-4xl font-semibold tracking-tight sm:text-6xl">
              Tus proyectos, de GitHub a Atlas
            </h1>
            <p className="mx-auto mt-5 max-w-lg font-subtitle text-base leading-relaxed text-atlas-muted sm:text-lg">
              Registra tus repositorios y consulta el estado de cada compilación en un solo lugar.
            </p>
          </section>
        </main>

        <footer className="border-t border-atlas-mist px-2 py-4 text-sm text-atlas-muted">
          Atlas · Universidad del Norte
        </footer>
      </div>
    </div>
  );
}
