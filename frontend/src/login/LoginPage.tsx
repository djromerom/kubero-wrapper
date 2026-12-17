import { fieldClassName, fieldLabelClassName, controlClassName } from '../shared/formStyles';
import AuthLayout from './AuthLayout';
import { useState } from 'react';
import { Link, useNavigate } from 'react-router-dom';
import { IconEye, IconEyeOff } from '@tabler/icons-react';
import { api } from '../api';
import { useAuth } from './AuthContext';

export default function LoginPage() {
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [passwordVisible, setPasswordVisible] = useState(false);
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(false);
  const { login } = useAuth();
  const navigate = useNavigate();

  async function submitLocal(event: React.FormEvent) {
    event.preventDefault();
    if (loading) return;
    const form = event.currentTarget as HTMLFormElement;
    if (!form.checkValidity()) {
      setError(
        !email.trim() || !password
          ? 'Ingresa tu correo y tu contraseña.'
          : 'Ingresa un correo electrónico válido.'
      );
      form.querySelector<HTMLInputElement>('input:invalid')?.focus();
      return;
    }
    setError('');
    setLoading(true);
    try {
      const response = await api.login({ email, password });
      login(response.token, response.user);
      const homeByRole = { atlas: '/admin/users', admin: '/admin', developer: '/projects' };
      navigate(homeByRole[response.user.role], { replace: true });
    } catch (cause) {
      setError((cause as Error).message);
    } finally {
      setLoading(false);
    }
  }

  return (
    <AuthLayout
      className="grid min-h-dvh grid-rows-[1fr_auto_1fr] justify-items-center bg-atlas-mist"
      cardClassName="row-start-2 rounded-2xl"
      belowCard={
        <div className="row-start-3 w-full max-w-sm text-center" aria-live="polite" aria-atomic="true">
          {error && (
            <p key={error} className="animate-message-fade px-2 pt-2 text-sm leading-5 wrap-anywhere text-atlas-red motion-reduce:animate-none">
              {error}
            </p>
          )}
          {loading && <span className="sr-only">Comprobando tus credenciales…</span>}
        </div>
      }
    >
      <h1 className="mb-8 text-left text-2xl font-semibold tracking-tight">Bienvenido/a a Atlas</h1>
      <form onSubmit={submitLocal} noValidate aria-busy={loading} className="space-y-6">
        <label className={fieldClassName}>
          <span className={fieldLabelClassName}>Correo electrónico</span>
          <input type="email" autoComplete="username" required value={email} onChange={(event) => setEmail(event.target.value)} className={controlClassName} />
        </label>
        <div className={fieldClassName}>
          <label htmlFor="login-password" className={fieldLabelClassName}>Contraseña</label>
          <input id="login-password" type={passwordVisible ? 'text' : 'password'} autoComplete="current-password" required value={password} onChange={(event) => setPassword(event.target.value)} className={`${controlClassName} pr-14 [&::-ms-reveal]:hidden`} />
          <button type="button" aria-controls="login-password" aria-label={passwordVisible ? 'Ocultar contraseña' : 'Mostrar contraseña'}
            onClick={() => setPasswordVisible((visible) => !visible)}
            className="absolute inset-y-1 right-1 grid aspect-square place-items-center rounded-md text-atlas-muted hover:bg-atlas-mist hover:text-atlas-ink focus-visible:outline-2 focus-visible:outline-atlas-red">
            {passwordVisible ? <IconEyeOff size={19} aria-hidden="true" /> : <IconEye size={19} aria-hidden="true" />}
          </button>
        </div>
        <button disabled={loading} className="w-full rounded-lg bg-atlas-red px-4 py-3 font-medium text-white hover:bg-atlas-ink disabled:opacity-50">
          {loading ? 'Iniciando…' : 'Iniciar sesión'}
        </button>
      </form>
      <Link to="/register" className="mt-5 block text-center text-sm font-medium text-atlas-red hover:underline">
        Crear cuenta
      </Link>
    </AuthLayout>
  );
}
