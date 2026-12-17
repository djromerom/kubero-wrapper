import ClusterPage from './content/ClusterPage';
import DocumentationPage from './content/DocumentationPage';
import { BrowserRouter, Routes, Route, Navigate } from 'react-router-dom';
import { AuthProvider } from './login/AuthContext';
import LoginPage from './login/LoginPage';
import RegisterPage from './login/RegisterPage';
import LandingPage from './LandingPage';

import DashboardPage from './content/DashboardPage';
import ProjectDetailPage from './content/ProjectDetailPage';
import AdminPage from './content/AdminPage';
import UsersPage from './content/UsersPage';
import Layout from './Layout';
import ProtectedRoute from './login/ProtectedRoute';
import AdminRoute from './login/AdminRoute';
import ToastProvider from './shared/ToastProvider';

export default function App() {
  const protectedLayout = (
    <ProtectedRoute>
      <Layout />
    </ProtectedRoute>
  );
  const clusterPage = (
    <AdminRoute>
      <ClusterPage />
    </AdminRoute>
  );
  const platformProjectsPage = (
    <AdminRoute>
      <AdminPage />
    </AdminRoute>
  );

  return (
    <BrowserRouter>
      <AuthProvider>
        <ToastProvider>
          <Routes>
            <Route path="/" element={<LandingPage />} />
            <Route path="/login" element={<LoginPage />} />
            <Route path="/register" element={<RegisterPage />} />
            <Route element={protectedLayout}>
              <Route path="projects" element={<DashboardPage />} />
              <Route path="docs" element={<DocumentationPage />} />
              <Route path="documentacion" element={<Navigate to="/docs" replace />} />
              <Route path="como-desplegar" element={<Navigate to="/docs" replace />} />
              <Route path="projects/:id" element={<ProjectDetailPage />} />
              <Route path="admin" element={clusterPage} />
              <Route path="admin/projects" element={platformProjectsPage} />
              <Route path="admin/users" element={<AdminRoute role="atlas"><UsersPage /></AdminRoute>} />
            </Route>
            <Route path="*" element={<Navigate to="/" />} />
          </Routes>
        </ToastProvider>
      </AuthProvider>
    </BrowserRouter>
  );
}
