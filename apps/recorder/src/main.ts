// SPDX-License-Identifier: AGPL-3.0-only
import 'allo-font/allo-friendly.css';
import './app.css';
import { mount } from 'svelte';
import App from './App.svelte';
import { desktop } from './lib/recorder.svelte.ts';

// The desktop window fills itself and scrolls inside; the widget is only as tall as what it shows.
document.documentElement.classList.add(desktop ? 'is-desktop' : 'is-widget');
mount(App, { target: document.getElementById('app')! });
