import { createRoot } from 'react-dom/client';
import CometCardDemo from './components/comet-card-demo';
import { CardEntrance } from './components/card-entrance';
import { CenteredCard } from './components/centered-card';

const main = document.querySelector<HTMLElement>('.login-main');
const container = document.getElementById('login-card');

document.addEventListener('contextmenu', event => event.preventDefault());
document.addEventListener('dragstart', event => {
  if (event.target instanceof Element && event.target.closest('img')) event.preventDefault();
});

if (new URLSearchParams(location.search).get('diagnostic') === 'static') {
  if (main) main.hidden = true;
} else if (container) {
  createRoot(container).render(<CenteredCard><CardEntrance>{theme => <CometCardDemo theme={theme} />}</CardEntrance></CenteredCard>);
}
