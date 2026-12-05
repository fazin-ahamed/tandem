// SPDX-License-Identifier: AGPL-3.0-only
// The install commands open on the visitor's system and copy with one button.
const agent = navigator.userAgent;
const windows = /Windows/.test(agent);
const check = value => { document.querySelector(`input[value="${value}"]`).checked = true; };
if (windows) check('windows');
check(`os-${windows ? 'windows' : /Mac OS|Macintosh/.test(agent) && !/iPhone|iPad/.test(agent) ? 'mac' : 'linux'}`);

for (const button of document.querySelectorAll('.cmd .copy')) {
  const command = button.previousElementSibling;
  button.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(command.textContent);
      button.classList.add('is-done');
      button.setAttribute('aria-label', 'Copied');
    } catch {
      getSelection().selectAllChildren(command);
      button.setAttribute('aria-label', 'Selected, press Ctrl+C');
    }
    setTimeout(() => {
      button.classList.remove('is-done');
      button.setAttribute('aria-label', 'Copy');
    }, 2000);
  });
}
