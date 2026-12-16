import { execFileSync, spawn, type ChildProcess } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { initializeApp, deleteApp, type FirebaseApp } from 'firebase/app';
import {
  connectAuthEmulator,
  createUserWithEmailAndPassword,
  deleteUser,
  getAuth,
  onAuthStateChanged,
  signInWithEmailAndPassword,
  signOut,
  updatePassword,
  updateProfile,
  type Auth,
} from 'firebase/auth';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '../..');

function getFreePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      if (!addr || typeof addr === 'string') {
        srv.close(() => reject(new Error('Failed to get ephemeral port')));
        return;
      }
      const { port } = addr;
      srv.close((err) => (err ? reject(err) : resolve(port)));
    });
  });
}

async function waitForPort(host: string, port: number, timeoutMs = 15000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const ok = await new Promise<boolean>((resolve) => {
      const socket = net.createConnection({ host, port });
      socket.once('connect', () => {
        socket.end();
        resolve(true);
      });
      socket.once('error', () => {
        socket.destroy();
        resolve(false);
      });
    });
    if (ok) return;
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`Timed out waiting for ${host}:${port}`);
}

function resolveBin(envVar: string, binName: string): string {
  if (process.env[envVar]) return process.env[envVar]!;
  const ext = process.platform === 'win32' ? '.exe' : '';
  return path.join(repoRoot, 'target', 'debug', `${binName}${ext}`);
}

describe('Firebase JS SDK compatibility (firebase/auth)', () => {
  let dataDir: string;
  let consoleProc: ChildProcess | undefined;
  let authProc: ChildProcess | undefined;
  let fbApp: FirebaseApp | undefined;
  let auth: Auth;

  const testEmail = `sdk-e2e-${Date.now()}@example.com`;
  const initialPassword = 'Password123!';
  const updatedPassword = 'NewPassword456!';

  beforeAll(async () => {
    dataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'flamebaze-sdk-e2e-'));
    const consolePort = await getFreePort();
    const authPort = await getFreePort();

    const consoleBin = resolveBin('FLAMEBAZE_CONSOLE_BIN', 'flamebaze-console');
    const authBin = resolveBin('FLAMEBAZE_AUTH_BIN', 'flamebaze-auth');

    const baseEnv = {
      ...process.env,
      FLAMEBAZE_HOST: '127.0.0.1',
      FLAMEBAZE_DATA_DIR: dataDir,
      FLAMEBAZE_CONSOLE_PORT: String(consolePort),
      FLAMEBAZE_AUTH_PORT: String(authPort),
    };

    // Create admin non-interactively
    execFileSync(
      consoleBin,
      ['admin', 'create', 'e2e_admin', '--password', 'e2e-admin-password-123'],
      { env: baseEnv, stdio: 'pipe' },
    );

    consoleProc = spawn(consoleBin, [], { env: baseEnv, stdio: 'inherit' });
    authProc = spawn(authBin, [], { env: baseEnv, stdio: 'inherit' });

    await waitForPort('127.0.0.1', consolePort);
    await waitForPort('127.0.0.1', authPort);

    const consoleUrl = `http://127.0.0.1:${consolePort}`;

    // Log in to console
    const loginRes = await fetch(`${consoleUrl}/api/login`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        username: 'e2e_admin',
        password: 'e2e-admin-password-123',
      }),
    });
    expect(loginRes.ok).toBe(true);
    const setCookie = loginRes.headers.get('set-cookie');
    expect(setCookie).toBeTruthy();
    const cookie = setCookie!.split(';')[0];

    // Create app
    const createAppRes = await fetch(`${consoleUrl}/api/apps`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Cookie: cookie,
      },
      body: JSON.stringify({
        name: 'SDK E2E App',
        project_id: 'sdk-e2e-app',
      }),
    });
    expect(createAppRes.status).toBe(201);
    const appRecord = (await createAppRes.json()) as {
      project_id: string;
      api_key: string;
    };

    // Enable Email/Password provider for the app
    const provRes = await fetch(
      `${consoleUrl}/api/apps/${appRecord.project_id}/auth/providers`,
      {
        method: 'PUT',
        headers: {
          'Content-Type': 'application/json',
          Cookie: cookie,
        },
        body: JSON.stringify({
          email_password_enabled: true,
          email_enumeration_protection: false,
          google_enabled: false,
          google_client_id: '',
          google_client_secret: '',
          phone_password_enabled: false,
          phone_otp_enabled: false,
        }),
      },
    );
    expect(provRes.ok).toBe(true);

    fbApp = initializeApp({
      apiKey: appRecord.api_key,
      projectId: appRecord.project_id,
      authDomain: 'localhost',
    });
    auth = getAuth(fbApp);
    connectAuthEmulator(auth, `http://127.0.0.1:${authPort}`, {
      disableWarnings: true,
    });
  });

  afterAll(async () => {
    if (fbApp) {
      await deleteApp(fbApp).catch(() => {});
    }
    consoleProc?.kill('SIGTERM');
    authProc?.kill('SIGTERM');
    if (dataDir) {
      fs.rmSync(dataDir, { recursive: true, force: true });
    }
  });

  it('creates user with email/password and triggers onAuthStateChanged', async () => {
    const observedUids: Array<string | null> = [];
    const unsubscribe = onAuthStateChanged(auth, (u) => {
      observedUids.push(u ? u.uid : null);
    });

    const cred = await createUserWithEmailAndPassword(auth, testEmail, initialPassword);
    expect(cred.user.email).toBe(testEmail);
    expect(cred.user.uid).toBeTruthy();

    await new Promise((r) => setTimeout(r, 100));
    unsubscribe();
    expect(observedUids).toContain(cred.user.uid);
  });

  it('signs out and signs back in with email and password', async () => {
    const prevUid = auth.currentUser?.uid;
    expect(prevUid).toBeTruthy();

    await signOut(auth);
    expect(auth.currentUser).toBeNull();

    const cred = await signInWithEmailAndPassword(auth, testEmail, initialPassword);
    expect(cred.user.uid).toBe(prevUid);
    expect(cred.user.email).toBe(testEmail);
  });

  it('forces ID token refresh via getIdToken(true)', async () => {
    const user = auth.currentUser!;
    expect(user).toBeTruthy();

    const refreshedToken = await user.getIdToken(true);
    expect(typeof refreshedToken).toBe('string');
    expect(refreshedToken.split('.').length).toBe(3);
  });

  it('updates profile displayName and persists it', async () => {
    const user = auth.currentUser!;
    await updateProfile(user, { displayName: 'Flamebaze Tester' });
    await user.reload();
    expect(auth.currentUser?.displayName).toBe('Flamebaze Tester');
  });

  it('updates password and allows signing in with new password', async () => {
    const user = auth.currentUser!;
    await updatePassword(user, updatedPassword);
    await signOut(auth);

    const cred = await signInWithEmailAndPassword(auth, testEmail, updatedPassword);
    expect(cred.user.email).toBe(testEmail);
  });

  it('deletes the user and rejects subsequent sign-in', async () => {
    const user = auth.currentUser!;
    await deleteUser(user);
    expect(auth.currentUser).toBeNull();

    await expect(
      signInWithEmailAndPassword(auth, testEmail, updatedPassword),
    ).rejects.toThrow();
  });
});
