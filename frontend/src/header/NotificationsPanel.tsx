export default function NotificationsPanel() {
  return (
    <section id="notifications-panel" aria-labelledby="notifications-title"
      className="absolute top-full -right-6 z-50 mt-2 w-72 max-w-[calc(100vw-1.5rem)] rounded-xl border border-atlas-mist bg-white p-4 shadow-lg md:right-0">
      <h2 id="notifications-title" className="mb-1 text-lg leading-tight">Notificaciones</h2>
      <p className="text-sm text-atlas-muted">
        Las notificaciones estarán disponibles al conectar el servicio.
      </p>
    </section>
  );
}
