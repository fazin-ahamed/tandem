import { browser } from 'wxt/browser';
import { trackT3 } from './t3-interactions';
import { LOCAL_HOSTS } from './sites';

export function installTrial() {
  if (!LOCAL_HOSTS.some(host => host === location.hostname) || browser.extension.inIncognitoContext)
    return;
  const control = trackT3(request => browser.runtime.sendMessage({kind:'t3-private', request}));
  browser.runtime.onMessage.addListener((message: unknown, sender) => {
    if (sender.id !== browser.runtime.id || sender.tab || typeof message !== 'string') return;
    const reply = control(message);
    if (reply) return Promise.resolve(reply);
  });
  browser.storage.onChanged.addListener(changes => { if (changes.settings) control('t3-stop'); });
}
