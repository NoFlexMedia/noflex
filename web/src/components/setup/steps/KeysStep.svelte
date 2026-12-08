<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Database from "phosphor-svelte/lib/Database";
  import HardDrives from "phosphor-svelte/lib/HardDrives";
  import Key from "phosphor-svelte/lib/Key";
  import LockSimple from "phosphor-svelte/lib/LockSimple";
  import Vault from "phosphor-svelte/lib/Vault";
  import DatabaseEncryption from "$components/admin/DatabaseEncryption.svelte";
  import PhotoKeyBackup from "$components/admin/PhotoKeyBackup.svelte";
  import Learn from "../Learn.svelte";
  import Step from "../Step.svelte";

  // What's encrypted on this server, what opens it, and keeping a copy of that elsewhere.
</script>

<Step eyebrow="Keeping it safe" title="Encryption keys" lead="Some of what this server stores is encrypted on its disk, so a stolen disk or a careless backup gives nothing away. Encryption is only as good as its key, though: lose the key and what it locks is gone for good." wide>
  <div class="s-grid">
    <section class="s-card">
      <div class="s-card-head"><span class="s-icon on"><Database size={19} /></span><div><h3>The database</h3><small>Your choice, below</small></div></div>
      <p>Accounts, watch history, settings and what plugins store, under <code>database.key</code>.</p>
    </section>
    <section class="s-card">
      <div class="s-card-head"><span class="s-icon on"><LockSimple size={19} /></span><div><h3>Encrypted photos</h3><small>Where their owner chose it</small></div></div>
      <p>Encrypted Photos libraries and every Locked Folder, under <code>photos.key</code>.</p>
    </section>
    <section class="s-card">
      <div class="s-card-head"><span class="s-icon"><HardDrives size={19} /></span><div><h3>Your media</h3><small>Never touched</small></div></div>
      <p>Films, shows, music and books stay as they are in your folders, readable by anything.</p>
    </section>
  </div>

  <section class="s-section">
    <h2>Encrypt the database?</h2>
    <p>Most servers should. Leave it off if you’d rather read the database with other tools, or can’t keep a key safe somewhere other than the server. You can change this later in Administration → General.</p>
    <DatabaseEncryption />
  </section>

  <section class="s-card backup">
    <PhotoKeyBackup />
  </section>

  <Learn title="Where to keep the copy">
    {#snippet figure()}
      <div class="flow">
        <div class="flow-node"><HardDrives size={18} /><strong>Server</strong>its disks and backups</div>
        <span class="flow-link"></span>
        <div class="flow-node lit"><Key size={18} /><strong>The keys</strong></div>
        <span class="flow-link" style:--d="0.7s"></span>
        <div class="flow-node"><Vault size={18} /><strong>Somewhere else</strong>a password manager</div>
      </div>
    {/snippet}
    <p><strong>Not beside the server’s backups.</strong> A backup with its key next to it is a backup anyone can read. A password manager, an encrypted USB stick in a drawer, or a printed copy all work.</p>
    <p><strong>If the server’s disk dies</strong>, restore its data folder from backup and put the key files back into it under the same names. Everything opens again.</p>
    <p>A key is made when something first needs it. If you start an encrypted Photos library or a Locked Folder later, back up again then; Administration → Photos keeps this button.</p>
  </Learn>
</Step>

<style>
  code { font-size: 0.82em; color: var(--text-2); }
  .backup { padding: 20px; }
</style>
