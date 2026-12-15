/** Whether this is the web console of riars-server (`web-console/`) and not the desktop
 *  app. What makes no sense on a server in another place is hidden there. */
export const isWeb: boolean = import.meta.env.VITE_RIARS_WEB === "1";
