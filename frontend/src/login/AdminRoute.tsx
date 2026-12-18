import type { ReactNode } from 'react';
import { Navigate } from 'react-router-dom';
import { useAuth } from './AuthContext';

export default function AdminRoute({ children, atlasOnly = false }: { children: ReactNode; atlasOnly?: boolean }) {
  const { isAdmin, user, loading } = useAuth();
  if (loading) return <div className="flex items-center justify-center h-screen">Cargando...</div>;
  if (!isAdmin || (atlasOnly && user?.role !== 'atlas')) return <Navigate to="/projects" replace />;
  return <>{children}</>;
}
