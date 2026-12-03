import { mount } from 'svelte';
import PopupApp from './PopupApp.svelte';

const target = document.getElementById('popup-app');
if (!target) {
  throw new Error('Missing #popup-app mount point');
}

mount(PopupApp, { target });
