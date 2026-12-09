# `flamebaze-storage` — Firebase JS SDK Endpoint Checklist

Tracks REST endpoints in `crates/storage` for compatibility with the official `firebase/storage` JS SDK (`connectStorageEmulator` and Firebase Storage REST API v0).

> Routes are mounted in [`crates/storage/src/lib.rs`](src/lib.rs). Currently only `/healthz` is implemented; all `/v0/b/{bucket}/o` endpoints are pending implementation.

---

## Health

| Status | Method | Endpoint | Firebase JS SDK / Purpose | Notes |
| :---: | :--- | :--- | :--- | :--- |
| [x] | `GET` | `/healthz` | Service health check | Returns `200 OK` |

---

## Object Upload (`/v0/b/{bucket}/o`)

| Status | Method | Endpoint | Firebase JS SDK / Purpose | Notes |
| :---: | :--- | :--- | :--- | :--- |
| [ ] | `POST` | `/v0/b/{bucket}/o?uploadType=media` | `uploadBytes`, `uploadString` | Simple raw media upload (`name` query param) |
| [ ] | `POST` | `/v0/b/{bucket}/o?uploadType=multipart` | `uploadBytes`, `uploadString` | Multipart upload with JSON metadata + media payload |
| [ ] | `POST` | `/v0/b/{bucket}/o?uploadType=resumable` | `uploadBytesResumable` (start) | Initiates resumable session; returns upload URL / `upload_id` |
| [ ] | `PUT` | `/v0/b/{bucket}/o?uploadType=resumable&upload_id={id}` | `uploadBytesResumable` (upload / finalize) | Uploads chunks or full payload (`X-Goog-Upload-Command: upload, finalize`) |
| [ ] | `PUT` | `/v0/b/{bucket}/o?uploadType=resumable&upload_id={id}` | `UploadTask.pause()`, `UploadTask.resume()` | Resumable status check (`X-Goog-Upload-Command: query`) |
| [ ] | `DELETE` | `/v0/b/{bucket}/o?uploadType=resumable&upload_id={id}` | `UploadTask.cancel()` | Cancels resumable session (`DELETE` or `X-Goog-Upload-Command: cancel`) |

---

## Object Download & Metadata (`/v0/b/{bucket}/o/{object}`)

| Status | Method | Endpoint | Firebase JS SDK / Purpose | Notes |
| :---: | :--- | :--- | :--- | :--- |
| [ ] | `GET` | `/v0/b/{bucket}/o/{object}` | `getMetadata`, `getDownloadURL` | Returns object metadata JSON including `downloadTokens` |
| [ ] | `GET` | `/v0/b/{bucket}/o/{object}?alt=media&token={token}` | `getBytes`, `getBlob`, `getStream`, download URL | Streams object bytes; supports `Range` requests (`206 Partial Content`) |
| [ ] | `PATCH` | `/v0/b/{bucket}/o/{object}` | `updateMetadata` | Partial metadata update (`customMetadata`, `contentType`, `cacheControl`, etc.) |
| [ ] | `PUT` | `/v0/b/{bucket}/o/{object}` | `updateMetadata` | Full metadata replacement (`customMetadata`, `contentType`, `cacheControl`, etc.) |
| [ ] | `DELETE` | `/v0/b/{bucket}/o/{object}` | `deleteObject` | Deletes the object and its metadata |

---

## Listing (`/v0/b/{bucket}/o`)

| Status | Method | Endpoint | Firebase JS SDK / Purpose | Notes |
| :---: | :--- | :--- | :--- | :--- |
| [ ] | `GET` | `/v0/b/{bucket}/o` | `list`, `listAll` | Supports `prefix`, `delimiter`, `maxResults`, and `pageToken` |
