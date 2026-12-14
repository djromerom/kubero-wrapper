import Header from './header/Header';
import Content from './content/Content';

export default function Layout() {
  return (
    <div className="min-h-screen overflow-x-clip bg-white p-3">
      <div className="mx-auto max-w-7xl px-6 lg:px-10">
        <Header />
        <Content />
      </div>
    </div>
  );
}
