import { Component, effect, inject, input, signal } from '@angular/core';
import { CommonModule } from '@angular/common';
import { FormsModule } from '@angular/forms';
import { HttpClient, HttpParams } from '@angular/common/http';
import { RouterLink } from '@angular/router';
import {
  LucideAngularModule,
  HardDrive,
  Folder,
  FolderPlus,
  Upload,
  File as FileIcon,
  Download,
  Trash2,
  Copy,
  Check,
  Plus,
  RefreshCw,
  X,
  ChevronRight,
  KeyRound,
  Shield,
  BarChart3,
  CheckCircle2,
} from 'lucide-angular';

export interface StorageBucket {
  name: string;
  projectId: string;
  isDefault: boolean;
  createdAt: string;
}

export interface StorageObjectItem {
  kind: string;
  name: string;
  bucket: string;
  generation: string;
  metageneration: string;
  contentType: string;
  timeCreated: string;
  updated: string;
  size: string;
  etag: string;
  cacheControl?: string;
  downloadTokens?: string;
  metadata?: Record<string, string>;
}

interface ListObjectsResponse {
  prefixes?: string[];
  items: StorageObjectItem[];
  nextPageToken?: string;
}

interface StorageUsageSummary {
  totalBytes: number;
  objectCount: number;
  provider: string;
  maxStorageBytes: number;
}

type StorageTab = 'files' | 'rules' | 'usage';

@Component({
  selector: 'app-storage-panel',
  standalone: true,
  imports: [CommonModule, FormsModule, RouterLink, LucideAngularModule],
  template: `
    <div class="space-y-5">
      <!-- Storage Sub-tabs -->
      <div class="border-b border-slate-800 flex items-center gap-6">
        <button (click)="selectTab('files')" [class]="tabClass('files')">
          <lucide-icon [img]="HardDrive" [size]="15" aria-hidden="true"></lucide-icon>
          <span>Files</span>
        </button>
        <button (click)="selectTab('rules')" [class]="tabClass('rules')">
          <lucide-icon [img]="Shield" [size]="15" aria-hidden="true"></lucide-icon>
          <span>Rules</span>
        </button>
        <button (click)="selectTab('usage')" [class]="tabClass('usage')">
          <lucide-icon [img]="BarChart3" [size]="15" aria-hidden="true"></lucide-icon>
          <span>Usage</span>
        </button>
      </div>

      @if (activeTab() === 'files') {
      <!-- Top Header & Bucket Switcher -->
      <div class="bg-slate-900/90 border border-slate-800 rounded-2xl p-5 flex flex-wrap items-center justify-between gap-4">
        <div class="flex items-center gap-3 min-w-0">
          <div class="w-10 h-10 rounded-xl bg-emerald-500/15 border border-emerald-500/30 flex items-center justify-center shrink-0">
            <lucide-icon [img]="HardDrive" [size]="18" class="text-emerald-400" aria-hidden="true"></lucide-icon>
          </div>
          <div class="min-w-0">
            <div class="text-xs text-slate-400">Storage Bucket</div>
            <div class="flex items-center gap-2 mt-0.5">
              <select
                [ngModel]="resolvedBucket()"
                (ngModelChange)="selectBucket($event)"
                class="min-w-[220px] bg-slate-950 border border-slate-700 rounded-lg px-3 py-1.5 text-sm font-mono text-sky-400 focus:outline-none focus:border-sky-500"
              >
                @if (resolvedBucket() && !hasBucket(resolvedBucket())) {
                  <option [value]="resolvedBucket()">gs://{{ resolvedBucket() }}</option>
                }
                @for (b of buckets(); track b.name) {
                  <option [value]="b.name">gs://{{ b.name }}</option>
                }
              </select>
              <button
                (click)="showAddBucket.set(true)"
                class="px-2.5 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 border border-slate-700 text-xs text-slate-200 flex items-center gap-1"
              >
                <lucide-icon [img]="Plus" [size]="13" aria-hidden="true"></lucide-icon>
                <span>Add bucket</span>
              </button>
            </div>
          </div>
        </div>

        <div class="flex flex-wrap items-center gap-2">
          <button
            (click)="loadObjects()"
            class="p-2 rounded-lg bg-slate-800 hover:bg-slate-700 border border-slate-700 text-slate-300"
            title="Refresh"
          >
            <lucide-icon [img]="RefreshCw" [size]="15" aria-hidden="true"></lucide-icon>
          </button>
          <button
            (click)="showNewFolder.set(true)"
            class="px-3 py-2 rounded-lg bg-slate-800 hover:bg-slate-700 border border-slate-700 text-xs font-medium text-slate-200 flex items-center gap-1.5"
          >
            <lucide-icon [img]="FolderPlus" [size]="14" aria-hidden="true"></lucide-icon>
            <span>Create folder</span>
          </button>
          <label class="cursor-pointer px-3.5 py-2 rounded-lg bg-sky-400 hover:bg-sky-300 text-slate-950 text-xs font-semibold flex items-center gap-1.5">
            <lucide-icon [img]="Upload" [size]="14" aria-hidden="true"></lucide-icon>
            <span>{{ uploading() ? 'Uploading...' : 'Upload file' }}</span>
            <input type="file" multiple class="hidden" (change)="onFilesSelected($event)" [disabled]="uploading()" />
          </label>
        </div>
      </div>

      @if (errorMsg()) {
        <div class="bg-red-950/80 border border-red-900 text-red-200 rounded-xl px-4 py-3 text-xs flex items-center justify-between">
          <span>{{ errorMsg() }}</span>
          <button (click)="errorMsg.set('')" class="text-red-300 hover:text-white">
            <lucide-icon [img]="X" [size]="14" aria-hidden="true"></lucide-icon>
          </button>
        </div>
      }

      <!-- Add Bucket Inline Form -->
      @if (showAddBucket()) {
        <div class="bg-slate-900 border border-slate-700 rounded-xl p-4 flex flex-wrap items-end gap-3">
          <div class="flex-1 min-w-[200px]">
            <label class="block text-xs text-slate-400 mb-1">New Bucket Name</label>
            <input
              [(ngModel)]="newBucketName"
              placeholder="e.g. {{ projectId() }}-assets"
              class="w-full bg-slate-950 border border-slate-700 rounded-lg px-3 py-2 text-sm font-mono text-slate-100 focus:outline-none focus:border-sky-500"
            />
          </div>
          <button
            (click)="createBucket()"
            class="px-4 py-2 rounded-lg bg-sky-400 hover:bg-sky-300 text-slate-950 text-xs font-semibold"
          >
            Create
          </button>
          <button
            (click)="showAddBucket.set(false)"
            class="px-3 py-2 rounded-lg bg-slate-800 hover:bg-slate-700 text-slate-300 text-xs"
          >
            Cancel
          </button>
        </div>
      }

      <!-- Create Folder Inline Form -->
      @if (showNewFolder()) {
        <div class="bg-slate-900 border border-slate-700 rounded-xl p-4 flex flex-wrap items-end gap-3">
          <div class="flex-1 min-w-[200px]">
            <label class="block text-xs text-slate-400 mb-1">Folder Name</label>
            <input
              [(ngModel)]="newFolderName"
              placeholder="e.g. avatars"
              class="w-full bg-slate-950 border border-slate-700 rounded-lg px-3 py-2 text-sm text-slate-100 focus:outline-none focus:border-sky-500"
            />
          </div>
          <button
            (click)="createFolder()"
            class="px-4 py-2 rounded-lg bg-sky-400 hover:bg-sky-300 text-slate-950 text-xs font-semibold"
          >
            Create
          </button>
          <button
            (click)="showNewFolder.set(false)"
            class="px-3 py-2 rounded-lg bg-slate-800 hover:bg-slate-700 text-slate-300 text-xs"
          >
            Cancel
          </button>
        </div>
      }

      <!-- Main Explorer + Inspector Layout -->
      <div class="grid grid-cols-1 lg:grid-cols-3 gap-5">
        <!-- Files Table -->
        <div [class]="selectedObject() ? 'lg:col-span-2' : 'lg:col-span-3'" class="bg-slate-900/90 border border-slate-800 rounded-2xl overflow-hidden">
          <!-- Breadcrumbs -->
          <div class="px-4 py-3 border-b border-slate-800 bg-slate-950/60 flex items-center gap-1.5 text-xs overflow-x-auto">
            <button
              (click)="navigatePrefix('')"
              class="font-mono text-sky-400 hover:text-sky-300 shrink-0"
            >
              gs://{{ resolvedBucket() }}
            </button>
            @for (crumb of breadcrumbs(); track crumb.prefix) {
              <lucide-icon [img]="ChevronRight" [size]="13" class="text-slate-600 shrink-0" aria-hidden="true"></lucide-icon>
              <button
                (click)="navigatePrefix(crumb.prefix)"
                class="font-mono text-slate-300 hover:text-white shrink-0"
              >
                {{ crumb.label }}
              </button>
            }
          </div>

          @if (loading()) {
            <div class="p-8 text-center text-xs text-slate-400">Loading objects...</div>
          } @else if (prefixes().length === 0 && objects().length === 0) {
            <div class="p-10 text-center space-y-2">
              <div class="text-sm text-slate-300 font-medium">No files in this folder</div>
              <div class="text-xs text-slate-500">Upload a file or create a folder to get started.</div>
            </div>
          } @else {
            <table class="w-full text-left text-xs">
              <thead class="bg-slate-950/50 text-slate-400 border-b border-slate-800">
                <tr>
                  <th class="px-4 py-2.5 font-medium">Name</th>
                  <th class="px-4 py-2.5 font-medium">Size</th>
                  <th class="px-4 py-2.5 font-medium">Type</th>
                  <th class="px-4 py-2.5 font-medium text-right">Actions</th>
                </tr>
              </thead>
              <tbody class="divide-y divide-slate-800/70">
                @for (pref of prefixes(); track pref) {
                  <tr
                    (click)="navigatePrefix(pref)"
                    class="hover:bg-slate-800/50 cursor-pointer transition-colors"
                  >
                    <td class="px-4 py-3 flex items-center gap-2.5 text-slate-200 font-medium">
                      <lucide-icon [img]="Folder" [size]="15" class="text-amber-400 shrink-0" aria-hidden="true"></lucide-icon>
                      <span class="truncate">{{ folderLabel(pref) }}</span>
                    </td>
                    <td class="px-4 py-3 text-slate-500">—</td>
                    <td class="px-4 py-3 text-slate-500">Folder</td>
                    <td class="px-4 py-3 text-right"></td>
                  </tr>
                }
                @for (obj of objects(); track obj.name) {
                  <tr
                    (click)="selectObject(obj)"
                    [class]="selectedObject()?.name === obj.name ? 'bg-sky-500/10' : 'hover:bg-slate-800/50'"
                    class="cursor-pointer transition-colors"
                  >
                    <td class="px-4 py-3 flex items-center gap-2.5 text-slate-100">
                      <lucide-icon [img]="FileIcon" [size]="15" class="text-sky-400 shrink-0" aria-hidden="true"></lucide-icon>
                      <span class="truncate">{{ fileLabel(obj.name) }}</span>
                    </td>
                    <td class="px-4 py-3 text-slate-400 font-mono">{{ formatBytes(obj.size) }}</td>
                    <td class="px-4 py-3 text-slate-400 truncate max-w-[160px]">{{ obj.contentType }}</td>
                    <td class="px-4 py-3 text-right space-x-1" (click)="$event.stopPropagation()">
                      <a
                        [href]="downloadUrl(obj)"
                        target="_blank"
                        rel="noopener"
                        class="inline-flex p-1.5 rounded bg-slate-800 hover:bg-slate-700 text-slate-300"
                        title="Download"
                      >
                        <lucide-icon [img]="Download" [size]="13" aria-hidden="true"></lucide-icon>
                      </a>
                      <button
                        (click)="deleteObject(obj)"
                        class="inline-flex p-1.5 rounded bg-slate-800 hover:bg-red-900/60 text-slate-300 hover:text-red-300"
                        title="Delete"
                      >
                        <lucide-icon [img]="Trash2" [size]="13" aria-hidden="true"></lucide-icon>
                      </button>
                    </td>
                  </tr>
                }
              </tbody>
            </table>
          }
        </div>

        <!-- Inspector Drawer -->
        @if (selectedObject(); as sel) {
          <div class="bg-slate-900/90 border border-slate-800 rounded-2xl p-5 space-y-5">
            <div class="flex items-start justify-between gap-3">
              <div class="min-w-0">
                <div class="text-xs text-slate-400">File Inspector</div>
                <h3 class="text-sm font-semibold text-slate-100 break-all mt-0.5">{{ fileLabel(sel.name) }}</h3>
              </div>
              <button (click)="selectedObject.set(null)" class="text-slate-400 hover:text-slate-200 p-1">
                <lucide-icon [img]="X" [size]="15" aria-hidden="true"></lucide-icon>
              </button>
            </div>

            @if (sel.contentType.startsWith('image/')) {
              <div class="rounded-xl overflow-hidden border border-slate-800 bg-slate-950 flex items-center justify-center max-h-48">
                <img [src]="downloadUrl(sel)" [alt]="sel.name" class="max-h-48 object-contain" />
              </div>
            }

            <div class="space-y-2 text-xs border-t border-slate-800 pt-4">
              <div class="flex justify-between gap-2">
                <span class="text-slate-400">Size</span>
                <span class="font-mono text-slate-200">{{ formatBytes(sel.size) }}</span>
              </div>
              <div class="flex justify-between gap-2">
                <span class="text-slate-400">Type</span>
                <span class="font-mono text-slate-200 truncate">{{ sel.contentType }}</span>
              </div>
              <div class="flex justify-between gap-2">
                <span class="text-slate-400">Full Path</span>
                <span class="font-mono text-slate-300 truncate max-w-[180px]">{{ sel.name }}</span>
              </div>
            </div>

            <!-- Download Token & URL -->
            <div class="border-t border-slate-800 pt-4 space-y-2">
              <div class="flex items-center justify-between">
                <span class="text-xs font-medium text-slate-300 flex items-center gap-1.5">
                  <lucide-icon [img]="KeyRound" [size]="13" class="text-amber-400" aria-hidden="true"></lucide-icon>
                  <span>Download URL</span>
                </span>
                <button
                  (click)="regenerateToken(sel)"
                  class="text-[11px] text-sky-400 hover:text-sky-300"
                >
                  New token
                </button>
              </div>
              <div class="flex items-center gap-1.5">
                <input
                  readonly
                  [value]="downloadUrl(sel)"
                  class="flex-1 bg-slate-950 border border-slate-800 rounded-lg px-2.5 py-1.5 text-[11px] font-mono text-slate-300"
                />
                <button
                  (click)="copyUrl(downloadUrl(sel))"
                  class="p-2 rounded-lg bg-slate-800 hover:bg-slate-700 text-slate-200"
                >
                  <lucide-icon [img]="copied() ? Check : Copy" [size]="13" [class]="copied() ? 'text-emerald-400' : ''" aria-hidden="true"></lucide-icon>
                </button>
              </div>
            </div>

            <!-- Custom Metadata -->
            <div class="border-t border-slate-800 pt-4 space-y-2.5">
              <div class="text-xs font-medium text-slate-300">Custom Metadata</div>
              <div class="space-y-1.5">
                @for (entry of metadataEntries(); track $index) {
                  <div class="flex items-center gap-1.5">
                    <input
                      [(ngModel)]="entry.key"
                      placeholder="key"
                      class="w-1/2 bg-slate-950 border border-slate-800 rounded px-2 py-1 text-xs font-mono text-slate-200"
                    />
                    <input
                      [(ngModel)]="entry.value"
                      placeholder="value"
                      class="w-1/2 bg-slate-950 border border-slate-800 rounded px-2 py-1 text-xs font-mono text-slate-200"
                    />
                    <button (click)="removeMetaEntry($index)" class="text-slate-500 hover:text-red-400 p-1">
                      <lucide-icon [img]="X" [size]="12" aria-hidden="true"></lucide-icon>
                    </button>
                  </div>
                }
              </div>
              <div class="flex items-center justify-between pt-1">
                <button (click)="addMetaEntry()" class="text-xs text-sky-400 hover:text-sky-300">+ Add field</button>
                <button
                  (click)="saveCustomMetadata(sel)"
                  class="px-3 py-1.5 rounded-lg bg-sky-400 hover:bg-sky-300 text-slate-950 text-xs font-semibold"
                >
                  Save metadata
                </button>
              </div>
            </div>
          </div>
        }
      </div>
      } @else if (activeTab() === 'rules') {
        <!-- Rules Tab -->
        <div class="bg-slate-900/90 border border-slate-800 rounded-2xl p-6 space-y-4">
          <div class="flex items-center justify-between gap-4">
            <div>
              <h3 class="text-base font-semibold text-slate-100">Storage Security Rules</h3>
              <p class="text-xs text-slate-400 mt-0.5">
                Define read and write access policies for <span class="font-mono text-slate-200">{{ projectId() }}</span>.
              </p>
            </div>
            <button
              (click)="saveRules()"
              [disabled]="rulesSaving()"
              class="bg-sky-400 hover:bg-sky-300 disabled:opacity-50 text-slate-950 font-semibold text-xs px-4 py-2 rounded-lg transition-colors"
            >
              {{ rulesSaving() ? 'Publishing...' : 'Publish Rules' }}
            </button>
          </div>

          @if (rulesError()) {
            <div class="bg-red-950/80 border border-red-900 text-red-200 rounded-lg p-3 text-xs">
              {{ rulesError() }}
            </div>
          }
          @if (rulesSaved()) {
            <div class="bg-emerald-950/70 border border-emerald-800 text-emerald-200 rounded-lg p-3 text-xs flex items-center gap-2">
              <lucide-icon [img]="CheckCircle2" [size]="15" class="text-emerald-400" aria-hidden="true"></lucide-icon>
              <span>Storage security rules published.</span>
            </div>
          }

          <textarea
            rows="12"
            [(ngModel)]="rulesText"
            class="w-full bg-slate-950 border border-slate-800 focus:border-sky-500 rounded-xl p-4 text-xs font-mono text-sky-300 leading-relaxed outline-none"
          ></textarea>
        </div>
      } @else {
        <!-- Usage Tab -->
        <div class="space-y-5">
          @if (usageLoading()) {
            <div class="text-sm text-slate-400">Loading storage usage...</div>
          } @else {
            @if (usage(); as u) {
            <div class="grid grid-cols-1 sm:grid-cols-3 gap-4">
              <div class="bg-slate-900/90 border border-slate-800 rounded-2xl p-5">
                <div class="text-xs text-slate-400">Total Storage Used</div>
                <div class="text-2xl font-semibold text-slate-100 mt-1">{{ formatBytes(u.totalBytes.toString()) }}</div>
              </div>
              <div class="bg-slate-900/90 border border-slate-800 rounded-2xl p-5">
                <div class="text-xs text-slate-400">Total Objects</div>
                <div class="text-2xl font-semibold text-slate-100 mt-1">{{ u.objectCount }}</div>
              </div>
              <div class="bg-slate-900/90 border border-slate-800 rounded-2xl p-5">
                <div class="text-xs text-slate-400">Active Provider</div>
                <div class="text-2xl font-semibold text-sky-400 mt-1">{{ providerLabel(u.provider) }}</div>
              </div>
            </div>

            <div class="bg-slate-900/90 border border-slate-800 rounded-2xl p-6 space-y-3">
              <div class="flex items-center justify-between text-xs">
                <span class="font-medium text-slate-200">Storage Quota</span>
                <span class="font-mono text-slate-400">
                  {{ formatBytes(u.totalBytes.toString()) }} / {{ formatBytes(u.maxStorageBytes.toString()) }} ({{ usagePercent(u) }}%)
                </span>
              </div>
              <div class="w-full h-2.5 bg-slate-950 border border-slate-800 rounded-full overflow-hidden">
                <div
                  [style.width.%]="usagePercent(u)"
                  [class]="usagePercent(u) > 80 ? 'h-full bg-amber-400 transition-all' : 'h-full bg-sky-400 transition-all'"
                ></div>
              </div>
              <div class="pt-1 flex justify-end">
                <a routerLink="/settings" class="text-xs text-sky-400 hover:text-sky-300">
                  Configure provider &amp; quota in Admin Settings →
                </a>
              </div>
            </div>
            }
          }
        </div>
      }
    </div>
  `,
})
export class StoragePanelComponent {
  private http = inject(HttpClient);

  projectId = input.required<string>();
  storageUrl = input.required<string>();
  defaultBucket = input.required<string>();

  readonly HardDrive = HardDrive;
  readonly Folder = Folder;
  readonly FolderPlus = FolderPlus;
  readonly Upload = Upload;
  readonly FileIcon = FileIcon;
  readonly Download = Download;
  readonly Trash2 = Trash2;
  readonly Copy = Copy;
  readonly Check = Check;
  readonly Plus = Plus;
  readonly RefreshCw = RefreshCw;
  readonly X = X;
  readonly ChevronRight = ChevronRight;
  readonly KeyRound = KeyRound;
  readonly Shield = Shield;
  readonly BarChart3 = BarChart3;
  readonly CheckCircle2 = CheckCircle2;

  activeTab = signal<StorageTab>('files');
  rulesText = '';
  rulesSaving = signal(false);
  rulesSaved = signal(false);
  rulesError = signal('');
  usage = signal<StorageUsageSummary | null>(null);
  usageLoading = signal(false);

  buckets = signal<StorageBucket[]>([]);
  activeBucket = signal<string>('');
  currentPrefix = signal<string>('');
  prefixes = signal<string[]>([]);
  objects = signal<StorageObjectItem[]>([]);
  selectedObject = signal<StorageObjectItem | null>(null);
  metadataEntries = signal<{ key: string; value: string }[]>([]);

  loading = signal(false);
  uploading = signal(false);
  errorMsg = signal('');
  copied = signal(false);

  showAddBucket = signal(false);
  newBucketName = '';
  showNewFolder = signal(false);
  newFolderName = '';

  constructor() {
    effect(() => {
      const url = this.storageUrl();
      const pid = this.projectId();
      const def = this.defaultBucket();
      if (pid && !this.activeBucket()) {
        this.activeBucket.set(def || `${pid}.appspot.com`);
      }
      if (url && pid) {
        if (!this.activeBucket()) {
          this.activeBucket.set(def || `${pid}.appspot.com`);
        }
        this.loadBuckets();
        this.loadRules();
        this.loadUsage();
      }
    });
  }

  resolvedBucket(): string {
    return (
      this.activeBucket() ||
      this.defaultBucket() ||
      (this.projectId() ? `${this.projectId()}.appspot.com` : '')
    );
  }

  hasBucket(name: string): boolean {
    return this.buckets().some((b) => b.name === name);
  }

  selectTab(tab: StorageTab) {
    this.activeTab.set(tab);
    if (tab === 'usage') {
      this.loadUsage();
    }
  }

  tabClass(tab: StorageTab): string {
    const base = 'pb-3 text-sm font-medium border-b-2 transition-colors flex items-center gap-2 -mb-px';
    return this.activeTab() === tab
      ? `${base} border-sky-400 text-sky-400`
      : `${base} border-transparent text-slate-400 hover:text-slate-200`;
  }

  loadRules() {
    const pid = this.projectId();
    if (!pid) return;
    this.http
      .get<{ rulesText: string }>(`/api/apps/${encodeURIComponent(pid)}/storage/rules`)
      .subscribe({
        next: (res) => {
          this.rulesText = res.rulesText;
        },
      });
  }

  saveRules() {
    const pid = this.projectId();
    if (!pid) return;
    this.rulesSaving.set(true);
    this.rulesSaved.set(false);
    this.rulesError.set('');
    this.http
      .put<{ rulesText: string }>(`/api/apps/${encodeURIComponent(pid)}/storage/rules`, {
        rulesText: this.rulesText,
      })
      .subscribe({
        next: (res) => {
          this.rulesText = res.rulesText;
          this.rulesSaving.set(false);
          this.rulesSaved.set(true);
        },
        error: (err) => {
          this.rulesSaving.set(false);
          this.rulesError.set(err.error?.error || 'Failed to publish rules');
        },
      });
  }

  loadUsage() {
    const pid = this.projectId();
    if (!pid) return;
    this.usageLoading.set(true);
    this.http
      .get<StorageUsageSummary>(`/api/apps/${encodeURIComponent(pid)}/storage/usage`)
      .subscribe({
        next: (res) => {
          this.usage.set(res);
          this.usageLoading.set(false);
        },
        error: () => {
          this.usageLoading.set(false);
        },
      });
  }

  providerLabel(p: string): string {
    switch (p.toLowerCase()) {
      case 's3':
        return 'AWS S3';
      case 'r2':
        return 'Cloudflare R2';
      default:
        return 'Local';
    }
  }

  usagePercent(u: StorageUsageSummary): number {
    if (!u.maxStorageBytes) return 0;
    return Math.min(100, Math.round((u.totalBytes / u.maxStorageBytes) * 100));
  }

  loadBuckets() {
    const url = this.storageUrl();
    const pid = this.projectId();
    if (!url || !pid) return;

    const params = new HttpParams().set('projectId', pid);
    this.http.get<{ items: StorageBucket[] }>(`${url}/v0/b`, { params }).subscribe({
      next: (res) => {
        this.buckets.set(res.items);
        if (res.items.length > 0 && !res.items.some((b) => b.name === this.activeBucket())) {
          this.activeBucket.set(res.items[0].name);
        }
        this.loadObjects();
      },
      error: (err) => {
        this.errorMsg.set(err.error?.error?.message || 'Could not reach storage service');
      },
    });
  }

  selectBucket(name: string) {
    this.activeBucket.set(name);
    this.currentPrefix.set('');
    this.selectedObject.set(null);
    this.loadObjects();
  }

  createBucket() {
    const name = this.newBucketName.trim();
    if (!name) return;
    this.http
      .post<StorageBucket>(`${this.storageUrl()}/v0/b`, {
        name,
        projectId: this.projectId(),
      })
      .subscribe({
        next: (bucket) => {
          this.newBucketName = '';
          this.showAddBucket.set(false);
          this.buckets.update((list) => [...list, bucket]);
          this.selectBucket(bucket.name);
        },
        error: (err) => {
          this.errorMsg.set(err.error?.error?.message || 'Failed to create bucket');
        },
      });
  }

  loadObjects() {
    const bucket = this.resolvedBucket();
    const url = this.storageUrl();
    if (!bucket || !url) return;

    this.loading.set(true);
    let params = new HttpParams().set('delimiter', '/');
    if (this.currentPrefix()) {
      params = params.set('prefix', this.currentPrefix());
    }

    this.http.get<ListObjectsResponse>(`${url}/v0/b/${encodeURIComponent(bucket)}/o`, { params }).subscribe({
      next: (res) => {
        this.prefixes.set(res.prefixes || []);
        this.objects.set((res.items || []).filter((i) => !i.name.endsWith('/')));
        this.loading.set(false);
      },
      error: (err) => {
        this.loading.set(false);
        this.errorMsg.set(err.error?.error?.message || 'Failed to list objects');
      },
    });
  }

  navigatePrefix(prefix: string) {
    this.currentPrefix.set(prefix);
    this.selectedObject.set(null);
    this.loadObjects();
  }

  breadcrumbs(): { label: string; prefix: string }[] {
    const p = this.currentPrefix();
    if (!p) return [];
    const parts = p.split('/').filter(Boolean);
    const out: { label: string; prefix: string }[] = [];
    let acc = '';
    for (const part of parts) {
      acc += `${part}/`;
      out.push({ label: part, prefix: acc });
    }
    return out;
  }

  folderLabel(pref: string): string {
    const trimmed = pref.slice(this.currentPrefix().length);
    return trimmed.replace(/\/$/, '');
  }

  fileLabel(name: string): string {
    return name.slice(this.currentPrefix().length);
  }

  onFilesSelected(event: Event) {
    const inputEl = event.target as HTMLInputElement;
    const files = inputEl.files;
    if (!files || files.length === 0) return;

    this.uploading.set(true);
    const bucket = this.resolvedBucket();
    const url = this.storageUrl();
    if (!bucket || !url) {
      this.uploading.set(false);
      this.errorMsg.set('Storage bucket or URL is not ready yet.');
      return;
    }
    let remaining = files.length;

    Array.from(files).forEach((file) => {
      const objectName = `${this.currentPrefix()}${file.name}`;
      const uploadUrl = `${url}/v0/b/${encodeURIComponent(bucket)}/o?uploadType=media&name=${encodeURIComponent(objectName)}`;
      this.http
        .post<StorageObjectItem>(uploadUrl, file, {
          headers: { 'Content-Type': file.type || 'application/octet-stream' },
        })
        .subscribe({
          next: () => {
            remaining--;
            if (remaining === 0) {
              this.uploading.set(false);
              inputEl.value = '';
              this.loadObjects();
            }
          },
          error: (err) => {
            remaining--;
            this.errorMsg.set(err.error?.error?.message || `Failed to upload ${file.name}`);
            if (remaining === 0) {
              this.uploading.set(false);
              inputEl.value = '';
              this.loadObjects();
            }
          },
        });
    });
  }

  createFolder() {
    const name = this.newFolderName.trim().replace(/^\/+|\/+$/g, '');
    const bucket = this.resolvedBucket();
    if (!name || !bucket) return;
    const folderKey = `${this.currentPrefix()}${name}/`;
    const uploadUrl = `${this.storageUrl()}/v0/b/${encodeURIComponent(bucket)}/o?uploadType=media&name=${encodeURIComponent(folderKey)}`;
    this.http.post(uploadUrl, new Blob([]), { headers: { 'Content-Type': 'application/x-directory' } }).subscribe({
      next: () => {
        this.newFolderName = '';
        this.showNewFolder.set(false);
        this.loadObjects();
      },
      error: (err) => {
        this.errorMsg.set(err.error?.error?.message || 'Failed to create folder');
      },
    });
  }

  selectObject(obj: StorageObjectItem) {
    this.selectedObject.set(obj);
    const entries = Object.entries(obj.metadata || {}).map(([key, value]) => ({ key, value }));
    this.metadataEntries.set(entries);
  }

  deleteObject(obj: StorageObjectItem) {
    const encoded = encodeURIComponent(obj.name);
    this.http.delete(`${this.storageUrl()}/v0/b/${encodeURIComponent(obj.bucket)}/o/${encoded}`).subscribe({
      next: () => {
        if (this.selectedObject()?.name === obj.name) {
          this.selectedObject.set(null);
        }
        this.loadObjects();
      },
      error: (err) => {
        this.errorMsg.set(err.error?.error?.message || 'Failed to delete object');
      },
    });
  }

  downloadUrl(obj: StorageObjectItem): string {
    const token = obj.downloadTokens?.split(',')[0]?.trim() || '';
    const base = `${this.storageUrl()}/v0/b/${encodeURIComponent(obj.bucket)}/o/${encodeURIComponent(obj.name)}?alt=media`;
    return token ? `${base}&token=${encodeURIComponent(token)}` : base;
  }

  regenerateToken(obj: StorageObjectItem) {
    const newToken = crypto.randomUUID ? crypto.randomUUID() : Math.random().toString(36).slice(2);
    this.http
      .patch<StorageObjectItem>(
        `${this.storageUrl()}/v0/b/${encodeURIComponent(obj.bucket)}/o/${encodeURIComponent(obj.name)}`,
        { downloadTokens: newToken },
      )
      .subscribe({
        next: (updated) => {
          this.selectedObject.set(updated);
          this.loadObjects();
        },
        error: (err) => {
          this.errorMsg.set(err.error?.error?.message || 'Failed to regenerate token');
        },
      });
  }

  addMetaEntry() {
    this.metadataEntries.update((list) => [...list, { key: '', value: '' }]);
  }

  removeMetaEntry(idx: number) {
    this.metadataEntries.update((list) => list.filter((_, i) => i !== idx));
  }

  saveCustomMetadata(obj: StorageObjectItem) {
    const metadata: Record<string, string> = {};
    for (const entry of this.metadataEntries()) {
      const k = entry.key.trim();
      if (k) metadata[k] = entry.value;
    }
    this.http
      .patch<StorageObjectItem>(
        `${this.storageUrl()}/v0/b/${encodeURIComponent(obj.bucket)}/o/${encodeURIComponent(obj.name)}`,
        { metadata },
      )
      .subscribe({
        next: (updated) => {
          this.selectObject(updated);
          this.loadObjects();
        },
        error: (err) => {
          this.errorMsg.set(err.error?.error?.message || 'Failed to update metadata');
        },
      });
  }

  copyUrl(val: string) {
    navigator.clipboard.writeText(val);
    this.copied.set(true);
    setTimeout(() => this.copied.set(false), 1800);
  }

  formatBytes(raw: string): string {
    const bytes = Number(raw) || 0;
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }
}
