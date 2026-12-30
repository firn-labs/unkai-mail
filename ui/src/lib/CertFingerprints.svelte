<script lang="ts">
  /** What the user compares before trusting a server: the fingerprints of
   *  all certificates that each server presented. */
  import type { ProbedCert } from './api'
  import { m } from '../paraglide/messages'

  let { servers }: { servers: ProbedCert[] } = $props()
</script>

{#each servers as { host, chain }}
  <div class="uk-col gap-1.5 rounded-xl bg-(--uk-raised) px-4 py-3">
    <p class="uk-r">
      <span class="uk-m">{m.account_setup_cert_host_label()}</span>
      <span class="uk-mono wrap-anywhere">{host}</span>
    </p>
    <p class="uk-sm uk-m">{m.account_setup_cert_fingerprint({ count: chain.length - 1 })}</p>
    <ul class="uk-col gap-2">
      {#each chain as { sha256 }, i (sha256)}
        <li class="uk-mono wrap-anywhere">
          <span class="uk-m">{i === 0 ? m.account_settings_cert_leaf() : m.account_settings_cert_intermediate({ n: i })}</span>
          {sha256}
        </li>
      {/each}
    </ul>
  </div>
{/each}
