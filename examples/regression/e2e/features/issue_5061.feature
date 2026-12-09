@check_issue_5061
Feature: Check that issue 5061 does not reappear

	Scenario: A row that reads another keyed list does not rerun after its own removal
		Given I see the app
		And I can access regression test 5045
		When I select the link two lists
		Then I see group-1 has the text one / 2
		When I click the button remove-group-1
		And I wait 100ms
		Then I see group-2 has the text two / 2
		And I see stale-reads has the text 0

	Scenario: Rows of two lists that read each other do not rerun after their removal
		Given I see the app
		And I can access regression test 5045
		When I select the link two lists
		Then I see other-1 has the text one / 2
		And I see group-1 has the text one / 2
		When I click the button remove-both-1
		And I wait 100ms
		Then I see other-2 has the text two / 1
		And I see group-2 has the text two / 1
		And I see stale-reads has the text 0
