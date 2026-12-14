import type { ReactNode } from 'react';
import AtlasBrand from '../shared/AtlasBrand';

export default function AuthLayout({
  children,
  className = 'flex min-h-screen items-end justify-start bg-atlas-ink',
  cardClassName = 'rounded-3xl',
  belowCard,
}: {
  children: ReactNode;
  className?: string;
  cardClassName?: string;
  belowCard?: ReactNode;
}) {
  return (
    <main className={`p-4 ${className}`}>
      <section className={`w-full max-w-[400px] border border-white/[.15] bg-white p-4 shadow-[0_20px_65px_#00000030] ${cardClassName}`}>
        <div className="mb-4 flex justify-start">
          <AtlasBrand />
        </div>
        {children}
      </section>
      {belowCard}
    </main>
  );
}
