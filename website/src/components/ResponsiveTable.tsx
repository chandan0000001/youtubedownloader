type ResponsiveTableProps = {
  label: string;
  columns: readonly [string, string, string];
  rows: readonly (readonly [string, string, string])[];
};

/** Use a native table when there is room, and labeled records in narrow layouts. */
export function ResponsiveTable({
  label,
  columns,
  rows,
}: ResponsiveTableProps) {
  return (
    <div className="responsive-table">
      <div className="table-desktop">
        <table>
          <caption className="sr-only">{label}</caption>
          <thead>
            <tr>
              {columns.map((column) => (
                <th scope="col" key={column}>
                  {column}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map(([name, value, detail]) => (
              <tr key={name}>
                <th scope="row">{name}</th>
                <td>{value}</td>
                <td>{detail}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <div className="table-mobile" role="list" aria-label={label}>
        {rows.map(([name, value, detail]) => (
          <div className="table-record" role="listitem" key={name}>
            <h3>{name}</h3>
            <dl>
              <div>
                <dt>{columns[1]}</dt>
                <dd>{value}</dd>
              </div>
              <div>
                <dt>{columns[2]}</dt>
                <dd>{detail}</dd>
              </div>
            </dl>
          </div>
        ))}
      </div>
    </div>
  );
}
