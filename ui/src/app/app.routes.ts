import { Routes } from '@angular/router';
import { HomeComponent } from './pages/home/home.component';
import { AppWorkspaceComponent } from './pages/app-workspace/app-workspace.component';
import { LoginComponent } from './pages/login/login.component';
import { NoAdminComponent } from './pages/no-admin/no-admin.component';
import { AdminSettingsComponent } from './pages/admin-settings/admin-settings.component';
import { authGuard } from './auth.guard';

export const routes: Routes = [
  { path: '', component: HomeComponent, canActivate: [authGuard] },
  { path: 'settings', component: AdminSettingsComponent, canActivate: [authGuard] },
  { path: 'apps/:projectId', redirectTo: 'apps/:projectId/overview', pathMatch: 'full' },
  { path: 'apps/:projectId/:section', component: AppWorkspaceComponent, canActivate: [authGuard] },
  { path: 'login', component: LoginComponent },
  { path: 'no-admin', component: NoAdminComponent },
  { path: '**', redirectTo: '' },
];
