# Set up your VOLT server

This guide takes you from a fresh install to watching on your TV. VOLT asks for the same things on screen, one step at a time, and you can skip any of them.

## Before you start

- **A computer that stays on while people watch.** It needs to reach the folders with your films, shows and music. A network drive works if that computer can open it.
- **Your files in tidy folders.** Keep films, shows and music apart. These names match best:

  ```text
  Films/Harbour Lights (2021)/Harbour Lights (2021).mkv
  Shows/Tidewater/Season 01/Tidewater S01E01.mkv
  ```

- **VOLT Server, installed and running.** See the [README](../README.md) for Windows and Docker.

## 1. Create the owner account

On the computer that runs VOLT, open <http://localhost:7070/admin/> and choose a username and password. On Windows, you can also right-click the VOLT icon near the clock and select **Open server settings**.

The owner can change everything on the server. For safety, the account can only be created on that computer. If it has no screen, or if VOLT runs in Docker, use the command in [Run the server with Docker](../README.md#run-the-server-with-docker), then sign in from any device at home. If that device has to wait for approval, run `volt clients approve CODE` on the server with the code it shows.

## 2. Follow the setup

Setup opens by itself after you create the owner.

| Step | What to do | If you skip it |
| --- | --- | --- |
| **Name** | Pick a name people will recognise. | It keeps the name it has. |
| **Libraries** | Add one library for films, one for shows, one for music. Choose the folder and VOLT starts looking through it. | There is nothing to watch yet. |
| **Posters** | If it says **Not connected**, make a free account at [themoviedb.org](https://www.themoviedb.org/settings/api), copy the API key from its settings and paste it here. | Titles show their file names. |
| **Away from home** | Keep it at home only, use Tailscale, or turn on a secure web address. [Compare the choices](../README.md#watch-away-from-home). | VOLT only works at home. |
| **People** | Send each person an invite link. They choose their own password. | Only you can sign in. |
| **TVs and phones** | Scan the code with a phone, or enter the address in a VOLT app. Select **Approve** when the device appears. | You can approve devices later. |

Select **Finish later** to stop. The dashboard then shows **Continue setup**, which takes you back to where you were. To see the steps again after finishing, open **General** in the server settings and select **Setup guide**.

## 3. Check that it works

1. Open VOLT on your phone or TV and play a film.
2. If you turned on access from away, turn off Wi-Fi on your phone and open the address again.
3. Open **Backups** in the server settings and choose when VOLT saves a copy of its settings, accounts and watch history. Your films, shows and music aren't part of it.

## If something doesn't work

| What you see | What to do |
| --- | --- |
| "Finish setup on the server" | The server has no owner yet. Do step 1 on the computer that runs VOLT. |
| No files found | Check that the folder holds video or music files, and that the account VOLT runs under can open it. In Docker, use the path inside the container, such as `/media`. |
| "This server needs FFmpeg" | VOLT needs FFmpeg to read your files. Follow the steps in the message, then select **Check again**. |
| Titles have no posters | Do the **Posters** step. If only a few are wrong, open **Titles & artwork** and fix the match. |
| A phone or TV can't open the address | Put it on the same network as the server, not on guest Wi-Fi, and let VOLT through the computer's firewall. |
| A device says "Waiting for approval" | Open **Devices** in the server settings and approve the code it shows. |
| You forgot the owner's password | On the server, run `volt users set-password --username YOUR_NAME --password-stdin`, type a new password, press Enter, then Ctrl+D (Ctrl+Z and Enter on Windows). |
