import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { provideHttpClient } from '@angular/common/http';
import {
  HttpTestingController,
  provideHttpClientTesting,
} from '@angular/common/http/testing';
import {
  ActivatedRoute,
  convertToParamMap,
  provideRouter,
  Router,
} from '@angular/router';
import { of } from 'rxjs';
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';

import { ConfigService } from './config.service';
import { authGuard } from './auth.guard';
import { LoginComponent } from './pages/login/login.component';
import { NoAdminComponent } from './pages/no-admin/no-admin.component';
import { HomeComponent } from './pages/home/home.component';
import { AppWorkspaceComponent } from './pages/app-workspace/app-workspace.component';
import { AuthPanelComponent } from './pages/app-workspace/auth-panel.component';

describe('Flamebaze Console UI', () => {
  beforeEach(() => {
    TestBed.resetTestingModule();
    TestBed.configureTestingModule({
      providers: [
        provideHttpClient(),
        provideHttpClientTesting(),
        provideRouter([]),
      ],
    });
  });

  afterEach(() => {
    TestBed.inject(HttpTestingController).verify();
  });

  it('ConfigService loads /api/config', () => {
    const httpMock = TestBed.inject(HttpTestingController);
    const svc = TestBed.inject(ConfigService);
    let result: unknown;
    svc.loadConfig().subscribe((cfg) => {
      result = cfg;
    });

    const req = httpMock.expectOne('/api/config');
    expect(req.request.method).toBe('GET');
    req.flush({ admin_mode: 'password', has_admin: true });
    expect(result).toEqual({ admin_mode: 'password', has_admin: true });
  });

  it('authGuard redirects to /no-admin when has_admin is false', () => {
    const httpMock = TestBed.inject(HttpTestingController);
    const router = TestBed.inject(Router);
    const navSpy = vi.spyOn(router, 'navigate').mockResolvedValue(true);

    const guard$ = TestBed.runInInjectionContext(() =>
      authGuard({} as never, {} as never),
    );
    let allowed: boolean | undefined;
    (guard$ as unknown as { subscribe: (fn: (v: boolean) => void) => void }).subscribe(
      (v) => (allowed = v),
    );

    const cfgReq = httpMock.expectOne('/api/config');
    cfgReq.flush({ admin_mode: 'password', has_admin: false });

    expect(allowed).toBe(false);
    expect(navSpy).toHaveBeenCalledWith(['/no-admin']);
  });

  it('LoginComponent submits /api/login and shows error on 401', () => {
    const httpMock = TestBed.inject(HttpTestingController);
    const fixture = TestBed.createComponent(LoginComponent);
    const comp = fixture.componentInstance;
    fixture.detectChanges();

    httpMock.expectOne('/api/config').flush({ admin_mode: 'password', has_admin: true });

    comp.username = 'admin';
    comp.password = 'wrong';
    comp.onSubmit();

    const loginReq = httpMock.expectOne('/api/login');
    expect(loginReq.request.method).toBe('POST');
    loginReq.flush(
      { error: 'Invalid credentials' },
      { status: 401, statusText: 'Unauthorized' },
    );

    expect(comp.errorMessage()).toBe('Invalid credentials');
  });

  it('NoAdminComponent renders setup command', () => {
    const httpMock = TestBed.inject(HttpTestingController);
    const fixture = TestBed.createComponent(NoAdminComponent);
    fixture.detectChanges();
    httpMock.expectOne('/api/config').flush({ admin_mode: 'password', has_admin: false });
    const text = (fixture.nativeElement as HTMLElement).textContent || '';
    expect(text).toContain('admin create');
  });

  it('HomeComponent loads apps, filters, and creates an app', () => {
    const httpMock = TestBed.inject(HttpTestingController);
    const fixture = TestBed.createComponent(HomeComponent);
    const comp = fixture.componentInstance;
    fixture.detectChanges();

    httpMock.expectOne('/api/me').flush({ id: '1', username: 'admin', role: 'superadmin' });
    httpMock.expectOne('/api/apps').flush({
      apps: [
        { id: '1:1:web:a', name: 'Alpha', project_id: 'alpha', api_key: 'fb_a', created_at: '1' },
        { id: '1:2:web:b', name: 'Beta', project_id: 'beta', api_key: 'fb_b', created_at: '2' },
      ],
    });

    expect(comp.filteredApps().length).toBe(2);
    comp.searchTerm.set('alp');
    expect(comp.filteredApps().length).toBe(1);

    const router = TestBed.inject(Router);
    const navSpy = vi.spyOn(router, 'navigate').mockResolvedValue(true);

    comp.newAppName = 'Gamma';
    comp.newProjectId = 'gamma';
    comp.createApp();
    const createReq = httpMock.expectOne('/api/apps');
    expect(createReq.request.method).toBe('POST');
    createReq.flush({
      id: '1:3:web:c',
      name: 'Gamma',
      project_id: 'gamma',
      api_key: 'fb_c',
      created_at: '3',
    });
    expect(navSpy).toHaveBeenCalledWith(['/apps', 'gamma', 'overview']);
  });

  it('AppWorkspaceComponent loads app/secrets and builds Firebase JS SDK snippet', () => {
    TestBed.overrideProvider(ActivatedRoute, {
      useValue: {
        paramMap: of(convertToParamMap({ projectId: 'demo', section: 'overview' })),
      },
    });
    const httpMock = TestBed.inject(HttpTestingController);
    const fixture = TestBed.createComponent(AppWorkspaceComponent);
    const comp = fixture.componentInstance;
    fixture.detectChanges();

    httpMock.expectOne('/api/apps/demo').flush({
      id: '1:1:web:demo',
      name: 'Demo',
      project_id: 'demo',
      api_key: 'fb_demo',
      created_at: '1',
    });
    const secrets = {
      apiKey: 'fb_demo',
      authDomain: 'localhost',
      projectId: 'demo',
      storageBucket: 'demo.appspot.com',
      appId: '1:1:web:demo',
      flamebaze: {
        appName: 'Demo',
        consoleUrl: 'http://localhost:4000',
        authUrl: 'http://localhost:9099',
        flamestoreUrl: 'http://localhost:8080',
        storageUrl: 'http://localhost:9199',
        functionsUrl: 'http://localhost:5001',
      },
    };
    httpMock.expectOne('/api/apps/demo/secrets').flush(secrets);

    const snippet = comp.sdkSnippet(secrets);
    expect(snippet).toContain('connectAuthEmulator');
    expect(snippet).toContain('fb_demo');
  });

  it('AuthPanelComponent loads users/providers and saves provider settings', () => {
    const httpMock = TestBed.inject(HttpTestingController);
    const fixture = TestBed.createComponent(AuthPanelComponent);
    const panel = fixture.componentInstance;
    (panel as any).projectId = signal('demo');
    (panel as any).authUrl = signal('http://localhost:9099');
    fixture.detectChanges();

    const usersReq = httpMock.expectOne('/api/apps/demo/auth/users?page=1&page_size=10');
    usersReq.flush({ users: [], total: 0, page: 1, page_size: 10 });

    const provReq = httpMock.expectOne('/api/apps/demo/auth/providers');
    provReq.flush({
      email_password_enabled: false,
      email_enumeration_protection: true,
      google_enabled: false,
      google_client_id: '',
      google_client_secret: '',
      phone_password_enabled: false,
      phone_otp_enabled: false,
    });
    const domainsReq = httpMock.expectOne('/api/apps/demo/auth/domains');
    domainsReq.flush({ domains: ['localhost', '127.0.0.1'] });

    panel.activeTab.set('providers');
    panel.providersForm.email_password_enabled = true;
    panel.saveProviders();

    const saveReq = httpMock.expectOne('/api/apps/demo/auth/providers');
    expect(saveReq.request.method).toBe('PUT');
    saveReq.flush({ ...panel.providersForm });
    expect(panel.providersSaved()).toBe(true);
  });
});
