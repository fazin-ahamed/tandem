// SPDX-License-Identifier: AGPL-3.0-only
// Connections moved into Settings, next to the rest of the account.
import { redirect } from '@sveltejs/kit';

export const load = () => redirect(307, '/settings?section=devices');
