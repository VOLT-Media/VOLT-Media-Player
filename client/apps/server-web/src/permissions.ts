import type { AuthSnapshot } from "@volt/web-foundation";

function hasGlobalEntitlement(auth: AuthSnapshot, entitlement: string): boolean {
  return auth.access.global.includes(entitlement);
}

export function isAdmin(auth: AuthSnapshot): boolean {
  return auth.viewer?.profile.role === "admin";
}

export function canReadOperations(auth: AuthSnapshot): boolean {
  return isAdmin(auth) || hasGlobalEntitlement(auth, "operations_read");
}

export function canManageOperations(auth: AuthSnapshot): boolean {
  return isAdmin(auth) || hasGlobalEntitlement(auth, "operations_manage");
}

export function canManageBackups(auth: AuthSnapshot): boolean {
  return isAdmin(auth) || hasGlobalEntitlement(auth, "backups_manage");
}

export function canManageUsers(auth: AuthSnapshot): boolean {
  return isAdmin(auth) || hasGlobalEntitlement(auth, "users_manage");
}

export function canManageLibrary(auth: AuthSnapshot): boolean {
  return isAdmin(auth) || hasGlobalEntitlement(auth, "library_admin");
}
