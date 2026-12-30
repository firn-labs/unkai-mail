<script lang="ts">
  /** What the user compares before trusting a server: the fingerprints of
   *  all certificates that each server presented. */
  import type { ProbedCert } from './api'
  import { m } from '../paraglide/messages'

  let { servers }: { servers: ProbedCert[] } = $props()
</script>

{#each servers as { host, chain }}
  <p class="text-xs mb-1">
    <span class="text-surface-500">{m.account_setup_cert_host_label()}</span>
    <span class="font-mono">{host}</span>
  </p>
  <div class="text-xs mb-3">
    <p class="text-surface-500 mb-1">
      {m.account_setup_cert_fingerprint({ count: chain.length - 1 })}
    </p>
    <ul class="space-y-1">
      {#each chain as { sha256 }, i (sha256)}
        <li class="font-mono break-all">
          <span class="text-surface-500">{i === 0 ? m.account_settings_cert_leaf() : m.account_settings_cert_intermediate({ n: i })}</span>
          {sha256}
        </li>
      {/each}
    </ul>
  </div>
{/each}
