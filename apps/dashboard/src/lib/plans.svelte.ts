// SPDX-License-Identifier: AGPL-3.0-only
// What each agent's plan costs a month. Manual prices stay in
// this browser only: nothing here is sent to the server.
export type Plan = { tier: string; price: number };

const KEY = 'tandem.plans';

function load(): Record<string, Plan> {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? '{}');
    return raw && typeof raw === 'object' ? raw : {};
  } catch {
    return {};
  }
}

export const plans: Record<string, Plan> = $state(typeof localStorage === 'undefined' ? {} : load());

export function setPlan(agent: string, plan: Plan | null) {
  if (plan) plans[agent] = plan;
  else delete plans[agent];
  try {
    localStorage.setItem(KEY, JSON.stringify(plans));
  } catch {
    // Private windows can refuse storage; the plan still holds until the page closes.
  }
}

export const TIERS = ['Free', 'Go', 'Plus', 'Pro Lite', 'Pro', 'Max', 'Team', 'Business', 'Enterprise', 'Edu', 'API'] as const;

export const money = (n: number) => `$${n >= 100 || Number.isInteger(n) ? Math.round(n) : n.toFixed(2)}`;

/** Dollars per productive hour, or null when there's no plan or no hour to spread it over. */
export function perHour(price: number, seconds: number): number | null {
  return seconds >= 3600 && Number.isFinite(price) && price >= 0 ? price / (seconds / 3600) : null;
}

export function supportsPlan(id: string) {
  return id === 'claude' || id === 'claude-code' || id === 'codex';
}

export function tierName(tier?:string|null) {
  return tier === 'prolite' ? 'Pro Lite' : tier ? tier[0].toUpperCase()+tier.slice(1) : '';
}
