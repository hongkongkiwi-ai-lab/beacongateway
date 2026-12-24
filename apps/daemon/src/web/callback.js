'use strict';
history.replaceState(null, '', '/');
if ('BroadcastChannel' in window) {
  const channel = new BroadcastChannel('beacongw-oauth');
  channel.postMessage('refresh');
  channel.close();
}
document.querySelector('#done').onclick = () => window.close();
