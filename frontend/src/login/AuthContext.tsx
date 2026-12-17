import { createContext, useContext, useState, useEffect, type ReactNode } from 'react';
import { api, type User } from '../api';

interface AuthContextType {
  user: User | null;
  token: string | null;
  login: (token: string, user: User) => void;
  logout: () => void;
  isAdmin: boolean;
  loading: boolean;
}

const AuthContext = createContext<AuthContextType | null>(null);

function storedUser(): User | null {
  const value = localStorage.getItem('user');
  if (!value) return null;
  try {
    return JSON.parse(value) as User;
  } catch {
    localStorage.removeItem('user');
    return null;
  }
}

export function AuthProvider({ children }: { children: ReactNode }) {
  const [user, setUser] = useState<User | null>(storedUser);
  const [token, setToken] = useState<string | null>(() => localStorage.getItem('token'));
  const [loading, setLoading] = useState(true);

  useEffect(() => {
    if (!token) {
      setLoading(false);
      return;
    }
    const controller = new AbortController();
    let refreshing = false;
    const stillCurrent = () => !controller.signal.aborted && localStorage.getItem('token') === token;
    const refreshUser = async () => {
      if (refreshing || !stillCurrent()) return;
      refreshing = true;
      try {
        const current = await api.currentUser(controller.signal);
        if (stillCurrent()) {
          setUser(current);
          localStorage.setItem('user', JSON.stringify(current));
        }
      } catch (cause) {
        if (stillCurrent() && (cause as { status?: number }).status === 401) {
          localStorage.removeItem('token');
          localStorage.removeItem('user');
          setToken(null);
          setUser(null);
        }
      } finally {
        refreshing = false;
        if (stillCurrent()) setLoading(false);
      }
    };
    void refreshUser();
    window.addEventListener('focus', refreshUser);
    return () => {
      controller.abort();
      window.removeEventListener('focus', refreshUser);
    };
  }, [token]);

  const login = (newToken: string, newUser: User) => {
    localStorage.setItem('token', newToken);
    localStorage.setItem('user', JSON.stringify(newUser));
    setToken(newToken);
    setUser(newUser);
  };

  const logout = () => {
    localStorage.removeItem('token');
    localStorage.removeItem('user');
    setToken(null);
    setUser(null);
  };

  const isAdmin = user?.role === 'admin' || user?.role === 'atlas';
  return (
    <AuthContext.Provider value={{ user, token, login, logout, isAdmin, loading }}>
      {children}
    </AuthContext.Provider>
  );
}

export function useAuth() {
  const ctx = useContext(AuthContext);
  if (!ctx) throw new Error('useAuth must be used within AuthProvider');
  return ctx;
}
