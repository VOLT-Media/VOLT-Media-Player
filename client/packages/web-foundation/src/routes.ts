import type { AuthSnapshot } from "./runtime-types";

export const PLAYER_ROOT_ROUTE = "/player";
export const PLAYER_HOME_ROUTE = "/player";
export const PLAYER_SIGN_IN_ROUTE = "/player/sign-in";
export const PLAYER_WATCH_ROUTE = "/player/watch";
export const ADMIN_ROOT_ROUTE = "/admin";
export const ADMIN_SIGN_IN_ROUTE = "/admin/sign-in";
export const ADMIN_OPERATIONS_ROUTE = "/admin/operations";
export const ADMIN_HARDWARE_ACCELERATION_ROUTE = "/admin/hardware-acceleration";
export const ADMIN_AUDIT_ROUTE = "/admin/audit";
export const ADMIN_LIBRARY_ROUTE = "/admin/library";
export const ADMIN_USERS_ROUTE = "/admin/users";
export const ADMIN_SETUP_ROUTE = "/admin/setup";

export function firstAllowedAdminRoute(auth: AuthSnapshot): string | null {
  const grants = auth.access.global;
  if (auth.viewer?.profile.role === "admin" || grants.includes("operations_read")) return ADMIN_OPERATIONS_ROUTE;
  if (grants.includes("library_admin")) return ADMIN_LIBRARY_ROUTE;
  if (grants.includes("users_manage")) return ADMIN_USERS_ROUTE;
  return null;
}

export function playerLibraryRoute(librarySlug: string): string {
  return `${PLAYER_ROOT_ROUTE}/${librarySlug}`;
}

export function playerTitleRoute(librarySlug: string, titleSlug: string): string {
  return `${PLAYER_ROOT_ROUTE}/${librarySlug}/${titleSlug}`;
}

export function playerSeasonRoute(
  librarySlug: string,
  titleSlug: string,
  seasonSlug: string,
): string {
  return `${PLAYER_ROOT_ROUTE}/${librarySlug}/${titleSlug}/season/${seasonSlug}`;
}

export function playerWatchRoute(playableRef: string): string {
  return `${PLAYER_WATCH_ROUTE}/${encodeURIComponent(playableRef)}`;
}
