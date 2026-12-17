import type { ReactNode } from 'react';
import { Navigate } from 'react-router-dom';
import { useAuth } from './AuthContext';

export default function AdminRoute({ children, role = 'admin' }: { children: ReactNode; role?: 'admin' | 'atlas' }) {
  const { user, loading } = useAuth();
  if (loading) return <div className="flex items-center justify-center h-screen">Cargando...</div>;
  if (user?.role !== role) return <Navigate to="/projects" replace />;
  return <>{children}</>;
}
