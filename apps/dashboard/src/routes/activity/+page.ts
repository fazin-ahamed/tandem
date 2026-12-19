// SPDX-License-Identifier: AGPL-3.0-only
// Activity became Sessions. Old links and bookmarks land there, with the week they asked for.
import { redirect } from '@sveltejs/kit';
import type { PageLoad } from './$types';

export const load: PageLoad = ({ url }) => redirect(308, `/sessions${url.search}`);
