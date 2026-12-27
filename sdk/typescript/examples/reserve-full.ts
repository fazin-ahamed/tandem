// SPDX-License-Identifier: AGPL-3.0-only
// Program database example. The SDK never creates these tables or grants awards.
// Restrict approval creation/revocation to the program's own authorization service.
// Only this transaction may append reservations. Never recycle scope keys or approvals.
import type { Pool } from 'pg';
import type { FullClaimPin, Tandem } from '../src/index.js';

export const schema = `
CREATE TABLE claim_scope (
  scope_id uuid PRIMARY KEY, program_id uuid NOT NULL, member_id uuid NOT NULL, project_id uuid NOT NULL,
  active boolean NOT NULL DEFAULT true, generation bigint NOT NULL DEFAULT 0,
  UNIQUE(program_id, member_id, project_id)
);
CREATE TABLE claim_approval (
  scope_id uuid NOT NULL REFERENCES claim_scope, approval_id uuid NOT NULL, measurement_id uuid NOT NULL,
  revision text NOT NULL, amount_ms bigint NOT NULL CHECK (amount_ms BETWEEN 1 AND 9007199254740991),
  valid_until timestamptz NOT NULL, revoked boolean NOT NULL DEFAULT false,
  PRIMARY KEY(scope_id, approval_id)
);
CREATE TABLE claim_reservation (
  scope_id uuid NOT NULL, request_id uuid NOT NULL, approval_id uuid NOT NULL,
  PRIMARY KEY(scope_id,request_id), UNIQUE(scope_id,approval_id),
  FOREIGN KEY(scope_id,approval_id) REFERENCES claim_approval
);`;

interface Request {
  /** Trusted program session, scoped to the signed-in member, program and project. */
  scopeId: string;
  /** Immutable authorization issued by the program, never by a Tandem evidence response. */
  approvalId: string;
  /** Stable application request key. */
  requestId: string;
}

interface Row {
  generation: string; member_id: string; project_id: string; approval_id: string;
  measurement_id: string; revision: string; amount_ms: string; request_id: string | null;
}

function pin(row: Row): FullClaimPin {
  return {measurementId: row.measurement_id, projectId: row.project_id, revision: row.revision,
    allocatedMs: Number(row.amount_ms)};
}

/** Call only after program identity checks with a dedicated SDK client for that account.
 * A reservation holds the whole approved amount. It never awards it or infers a partial hold. */
export async function reserveFull(pool: Pool, client: Tandem, {scopeId, approvalId, requestId}: Request) {
  // Read proposed authority and complete prior set together. No network I/O inside the lock.
  const {rows} = await pool.query<Row>(`
    SELECT s.generation,s.member_id,s.project_id,a.approval_id,a.measurement_id,a.revision,a.amount_ms,r.request_id
      FROM claim_scope s JOIN claim_approval a USING(scope_id)
      LEFT JOIN claim_reservation r USING(scope_id,approval_id)
     WHERE s.scope_id=$1 AND s.active AND (r.request_id IS NOT NULL
            OR (a.approval_id=$2 AND NOT a.revoked AND a.valid_until>clock_timestamp()))
     LIMIT 11`, [scopeId,approvalId]);
  const proposal = rows.find(row => row.approval_id === approvalId);
  if (!proposal || rows.length>10 || (await client.me.get()).id !== proposal.member_id) return 'unresolved';
  const prior = rows.filter(row => row !== proposal && row.request_id !== null).map(pin);
  const expected = pin(proposal);
  const decision = await client.measurements.joint(prior,expected,expected.allocatedMs);
  const db = await pool.connect();
  try {
    await db.query('BEGIN');
    const current = await db.query<Row>(`
      SELECT s.generation,s.member_id,s.project_id,a.measurement_id,a.revision,a.amount_ms
        FROM claim_scope s JOIN claim_approval a USING(scope_id)
       WHERE s.scope_id=$1 AND a.approval_id=$2 AND s.active AND NOT a.revoked
       FOR UPDATE OF s,a`, [scopeId,approvalId]);
    const row = current.rows[0];
    // A lock wait may outlast the approval. Check the wall clock after acquiring both locks.
    const valid = await db.query(`
      SELECT 1 FROM claim_approval WHERE scope_id=$1 AND approval_id=$2
       AND valid_until>clock_timestamp()`, [scopeId,approvalId]);
    if (!row || !valid.rowCount || row.member_id!==proposal.member_id || row.project_id!==proposal.project_id ||
        row.measurement_id!==proposal.measurement_id || row.revision!==proposal.revision ||
        row.amount_ms!==proposal.amount_ms) {
      await db.query('ROLLBACK');
      return 'unresolved';
    }
    const replay = await db.query<{approval_id:string}>(`
      SELECT approval_id FROM claim_reservation WHERE scope_id=$1 AND request_id=$2`, [scopeId,requestId]);
    if (replay.rowCount) {
      await db.query('COMMIT');
      return replay.rows[0]!.approval_id===approvalId ? 'reserved' : 'conflict';
    }
    if (decision!=='established' || row.generation!==proposal.generation || proposal.request_id!==null) {
      await db.query('ROLLBACK');
      return 'unresolved';
    }
    await db.query('UPDATE claim_scope SET generation=generation+1 WHERE scope_id=$1',[scopeId]);
    await db.query('INSERT INTO claim_reservation VALUES ($1,$2,$3)',[scopeId,requestId,approvalId]);
    await db.query('COMMIT');
    return 'reserved';
  } catch (error) {
    await db.query('ROLLBACK');
    throw error;
  } finally { db.release(); }
}
