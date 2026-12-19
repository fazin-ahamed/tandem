// SPDX-License-Identifier: AGPL-3.0-only
import 'allo-font/allo-friendly.css';
import './app.css';
import { mount } from 'svelte';
import App from './App.svelte';

mount(App, { target: document.getElementById('app')! });
