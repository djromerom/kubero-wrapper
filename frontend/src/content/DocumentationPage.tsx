export default function DocumentationPage() {
  return (
    <article className="max-w-3xl space-y-6">
      <h1 className="text-5xl leading-none">Desplegar en Atlas</h1>
      <ol className="list-decimal space-y-3 pl-5 text-sm">
        <li>Inicia sesión en Atlas y vincula tu cuenta de GitHub.</li>
        <li>Elige un repositorio autorizado y la rama que quieres desplegar. Completa el nombre y el propósito.</li>
        <li>Pulsa «Registrar y desplegar». Atlas se encarga de construir y desplegar la aplicación.</li>
        <li>Sigue el avance en Mis proyectos. «Listo» indica que la aplicación corre en el clúster. Podrás abrir su enlace cuando figure como «Desplegado».</li>
      </ol>
      <section className="rounded-xl border border-amber-200 bg-amber-50 p-5 text-amber-950">
        <h2 className="text-2xl">Requiere atención</h2>
        <p className="mt-2 text-sm">Abre el detalle del proyecto para ver la etapa y el motivo. Si Atlas requiere un cambio en el repositorio, corrígelo en GitHub. Los fallos de infraestructura quedan visibles para el administrador.</p>
      </section>
    </article>
  );
}
